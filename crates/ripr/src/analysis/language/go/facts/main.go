// Command ripr-go-facts is the Go fact producer of ripr. It reads a request on
// standard input and writes a `ripr-go-facts-v1` packet on standard output.
//
// It uses only the standard library and the caller's installed Go toolchain.
// It never downloads a module, runs a test or executes the analysed program.
package main

import (
	"cmp"
	"context"
	"encoding/json"
	"fmt"
	"go/ast"
	"go/constant"
	"go/parser"
	"go/scanner"
	"go/token"
	"go/types"
	"os"
	"path/filepath"
	"runtime/debug"
	"slices"
	"sort"
	"strings"
	"time"
)

type tokenT = token.Token

const (
	tokLSS = token.LSS
	tokLEQ = token.LEQ
	tokGTR = token.GTR
	tokGEQ = token.GEQ
)

// verbose adds diagnostics on standard error for people working on this program.
var verbose = os.Getenv("RIPR_GO_FACTS_DEBUG") != ""

const schema = "ripr-go-facts-v1"

type request struct {
	Root     string        `json:"root"`
	Go       string        `json:"go"`
	BudgetMS int           `json:"budget_ms"`
	Files    []changedFile `json:"files"`
}

type changedFile struct {
	Path    string `json:"path"`
	Added   []int  `json:"added"`
	Removed []struct {
		Line int    `json:"line"`
		Text string `json:"text"`
	} `json:"removed"`
}

type packet struct {
	Schema     string       `json:"schema"`
	GoVersion  string       `json:"go_version"`
	GOOS       string       `json:"goos"`
	GOARCH     string       `json:"goarch"`
	Limits     []limitation `json:"limits"`
	Changes    []change     `json:"changes"`
	TestsTotal int          `json:"tests_total"`
	TimingMS   timing       `json:"timing_ms"`
	// Embedded lists the files that packages of the module embed.
	Embedded []string `json:"embedded"`
}

type timing struct {
	Load int64 `json:"load"`
	Walk int64 `json:"walk"`
}

type limitation struct {
	File string `json:"file"`
	Kind string `json:"kind"`
	Line int    `json:"line"` // new-file line, or 0 for the whole file
}

// change is one changed place and what the tests' inputs show about it.
type change struct {
	File      string    `json:"file"`
	Line      int       `json:"line"`
	EndLine   int       `json:"end_line"`
	Column    int       `json:"column"`
	Offset    int       `json:"offset"`
	EndOffset int       `json:"end_offset"`
	Package   string    `json:"package"`
	PkgDir    string    `json:"package_dir"`
	Owner     string    `json:"owner"`
	OwnerKind string    `json:"owner_kind"`
	OwnerLine int       `json:"owner_line"`
	Exported  bool      `json:"exported"`
	NewOwner  bool      `json:"new_owner"`
	Kind      siteKind  `json:"kind"`
	New       string    `json:"new"`
	Old       string    `json:"old,omitempty"`
	Verdict   string    `json:"verdict"`
	Reason    string    `json:"reason,omitempty"`
	Reaching  int       `json:"reaching_tests"`
	Tests     []testObs `json:"tests"`
	Missing   *missing  `json:"missing,omitempty"`
	Returns   []string  `json:"returns,omitempty"`
	// Nearest is the most direct test that calls the changed function, or a
	// test of the same package when none does.
	Nearest *testObs `json:"nearest,omitempty"`
	// ValueType is the type of a changed value; "error" is what callers of
	// errors.Is care about.
	ValueType string `json:"value_type,omitempty"`
	// Wording is true when only the text of a message changed.
	Wording   bool   `json:"wording,omitempty"`
	OldSource string `json:"old_source,omitempty"` // only with RIPR_GO_FACTS_DEBUG
	// TakenNames are the tests that the package of a gap already has.
	TakenNames []string `json:"taken_test_names,omitempty"`

	rewritten bool // unknown because the whole function changed too much
}

type testObs struct {
	Test    string `json:"test"`
	Case    string `json:"case,omitempty"`
	File    string `json:"file"`
	Line    int    `json:"line"`
	Package string `json:"package_dir"`
	Reaches bool   `json:"reaches"`
	Differs bool   `json:"differs"`
	Sees    bool   `json:"observes"`
	Values  string `json:"values,omitempty"`
	// Direct is true when the test's own body calls the changed function.
	Direct bool `json:"direct"`
	// Check is the kind of check that fails with the old behaviour. It is
	// empty unless this test notices an observed change.
	Check string `json:"check"`
	// Asserts is true when something the test runs may report a failure.
	Asserts bool `json:"asserts"`
}

type missing struct {
	Input  string `json:"input"`
	Effect string `json:"effect"`
}

func (in *interp) assumed(name string, args []val) {}

func main() {
	var req request
	if err := json.NewDecoder(os.Stdin).Decode(&req); err != nil {
		fmt.Fprintln(os.Stderr, "ripr-go-facts: bad request:", err)
		os.Exit(2)
	}
	out, err := run(req)
	if err != nil {
		fmt.Fprintln(os.Stderr, "ripr-go-facts:", err)
		os.Exit(1)
	}
	enc := json.NewEncoder(os.Stdout)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(out); err != nil {
		os.Exit(1)
	}
}

func run(req request) (*packet, error) {
	if req.BudgetMS <= 0 {
		req.BudgetMS = 60000
	}
	start := time.Now()
	debug.SetMemoryLimit(heapLimit * 3 / 4)
	deadline := start.Add(time.Duration(req.BudgetMS) * time.Millisecond)
	ctx, cancel := context.WithDeadline(context.Background(), deadline)
	defer cancel()
	root, err := filepath.EvalSymlinks(req.Root)
	if err != nil {
		return nil, err
	}
	if req.Go == "" {
		req.Go = "go"
	}
	changed := map[string]bool{}
	for _, f := range req.Files {
		changed[f.Path] = true
	}
	p, err := load(ctx, req.Go, root, changed)
	if err != nil {
		return nil, err
	}
	out := &packet{Schema: schema, GoVersion: p.goVer, GOOS: p.goos, GOARCH: p.goarch, Limits: []limitation{}, Changes: []change{}, Embedded: p.embedded}
	for _, f := range sortedKeys(p.limits) {
		out.Limits = append(out.Limits, limitation{File: f, Kind: p.limits[f]})
	}
	for _, dir := range sortedKeys(p.faults) {
		out.Limits = append(out.Limits, p.faults[dir])
	}
	g := buildGraph(p)
	out.TimingMS.Load = time.Since(start).Milliseconds()
	tests := g.tests()
	out.TestsTotal = len(tests)
	var files []*account
	for _, f := range req.Files {
		if strings.HasSuffix(f.Path, "_test.go") || p.limits[f.Path] != "" {
			continue
		}
		abs := filepath.Join(root, filepath.FromSlash(f.Path))
		src, err := os.ReadFile(abs)
		if err != nil {
			continue
		}
		if generated(src) {
			out.Limits = append(out.Limits, limitation{File: f.Path, Kind: "go_generated_source"})
			continue
		}
		if file := p.source(abs); file != nil {
			files = append(files, newAccount(f, p.fset, file, src))
		}
	}
	var sites []*site
	for _, a := range files {
		if a.unparsed {
			out.Limits = append(out.Limits, limitation{File: a.path, Kind: "go_previous_version_unparsed"})
		}
		found := changedSites(g, a, files)
		for _, s := range found {
			if a.stood(s) {
				s.kind = siteOpaque
			}
		}
		sites = append(sites, found...)
	}
	w := newWalker(g, root, deadline.Add(-time.Until(deadline)/10), totalSteps)
	out.Changes = append(out.Changes, w.verdicts(w.usable(sites), tests)...)
	// Package variables are initialised for every test of a package, so they
	// are followed last and on a smaller budget. Only a noticed change is
	// certain enough to report; for the rest the limit below stands.
	vars := newWalker(g, root, w.deadline, lostSteps)
	for _, a := range files {
		found := vars.verdicts(vars.usable(a.values), tests)
		for _, s := range a.values {
			if s.same {
				a.settle(s.old, s.node)
				continue
			}
			seen := false
			for _, c := range found {
				if c.Verdict == "observed" && c.Offset == p.fset.Position(s.node.Pos()).Offset {
					out.Changes = append(out.Changes, c)
					a.settle(s.old, nil)
					seen = true
				}
			}
			if !seen {
				a.open[p.fset.Position(s.node.Pos()).Line] = true
			}
		}
	}
	for _, a := range files {
		for _, l := range a.uncovered(out.Changes) {
			out.Limits = append(out.Limits, limitation{File: a.path, Kind: "go_change_not_evaluated", Line: l})
		}
	}
	out.TimingMS.Walk = time.Since(start).Milliseconds() - out.TimingMS.Load
	return out, nil
}

// usable drops the sites whose old and new version are one, and marks those whose old version no longer type-checks as not evaluated.
func (w *walker) usable(sites []*site) []*site {
	fs := w.g.p.fset
	var kept []*site
	for _, s := range sites {
		info := s.owner.u.info
		for _, x := range s.olds {
			if err := types.CheckExpr(fs, s.owner.u.pkg, s.node.Pos(), x, info); err != nil || s.otherNames(x) {
				s.kind, s.olds = siteOpaque, nil
				break
			}
		}
		if s.old != nil {
			if err := types.CheckExpr(fs, s.owner.u.pkg, s.node.Pos(), s.old, info); err != nil || s.otherNames(s.old) || s.otherType() {
				s.kind = siteOpaque
				s.old = nil
			} else if x, ok := s.node.(ast.Expr); ok && s.harmless(fs, x) {
				s.same = true
				continue
			}
		}
		kept = append(kept, s)
		w.sites[s.node] = s
	}
	return kept
}

// previous rebuilds the old file from the new one and the diff.
func previous(src []byte, f changedFile) []byte {
	lines := strings.SplitAfter(string(src), "\n")
	added := map[int]bool{}
	for _, l := range f.Added {
		added[l] = true
	}
	var kept []string
	for i, l := range lines {
		if !added[i+1] {
			kept = append(kept, l)
		}
	}
	removed := map[int]string{}
	for _, r := range f.Removed {
		removed[r.Line] = r.Text
	}
	total := len(kept) + len(removed)
	var b strings.Builder
	k := 0
	for i := 1; i <= total; i++ {
		if t, ok := removed[i]; ok {
			b.WriteString(t + "\n")
		} else if k < len(kept) {
			b.WriteString(kept[k])
			k++
		}
	}
	return []byte(b.String())
}

func generated(src []byte) bool {
	for _, l := range strings.Split(string(src), "\n") {
		if strings.HasPrefix(l, "// Code generated ") && strings.HasSuffix(strings.TrimSpace(l), " DO NOT EDIT.") {
			return true
		}
		if strings.HasPrefix(l, "package ") {
			return false
		}
	}
	return false
}

type walker struct {
	g        *graph
	sites    map[ast.Node]*site
	deadline time.Time
	root     string
	budget   int              // steps left for all tests
	apart    map[string]bool  // functions that a started process may run
	bodies   map[*fn]bool     // what bodySeen found
	left     map[*fn][]string // package variables that a test leaves different
	late     bool             // the time was up before it was known what each test runs
}

func newWalker(g *graph, root string, deadline time.Time, budget int) *walker {
	return &walker{g: g, root: root, deadline: deadline, budget: budget, sites: map[ast.Node]*site{}, bodies: map[*fn]bool{}, left: map[*fn][]string{}}
}

const (
	stepLimit  = 400000   // for one test
	totalSteps = 12000000 // for all tests of one request
	lostSteps  = 2000000  // once no gap can be claimed any more
	heapLimit  = 2 << 30  // bytes; past it a walk gives up instead of the machine
)

// walk evaluates one test, with one site optionally replaced by its previous
// behaviour, after the tests given as before.
func (w *walker) walk(t *fn, old *site, before ...*fn) *interp {
	in := w.walkOnce(t, old, false, before)
	if old != nil && in.unordered && !in.aborted {
		// Go ranges over a map in any order, so a result counts only when the
		// opposite order gives it too.
		b := w.walkOnce(t, old, true, before)
		if b.failed != in.failed || b.aborted {
			in.unsupported("a result that depends on map order")
			in.failed = false
		}
		in.check = min(in.check, b.check)
	}
	return in
}

func (in *interp) runTest(t *fn) {
	var args []val
	top := &testV{name: t.decl.Name.Name}
	if t.decl.Type.Params.NumFields() == 1 {
		args = []val{{k: kT, t: t.obj.Type().(*types.Signature).Params().At(0).Type(), ref: top}}
	}
	c := in.guard(func() ctl {
		in.invoke(t, t.u, t.decl.Type, nil, t.decl.Body, nil, nil, args, t.obj.Type().(*types.Signature))
		return cNext
	})
	if c != cPanic {
		c = in.guard(func() ctl { in.finish(top); return cNext })
	}
	if c == cPanic {
		if in.maybe == 0 {
			in.failed = true
		}
		in.mayFail = true
	}
	if len(args) == 0 {
		in.exampleOutput(t)
	}
}

func (w *walker) walkOnce(t *fn, old *site, reverse bool, before []*fn) *interp {
	in := newInterp(w.g, w.sites, stepLimit*(1+len(before)), w.deadline)
	in.test, in.override, in.inOld, in.reverse = t, old, old != nil, reverse
	start := 0
	func() {
		defer func() {
			if r := recover(); r != nil {
				if u, ok := r.(unwind); !ok || u.c == cAbort {
					in.aborted = true
				}
			}
		}()
		in.fr = &frame{own: t, u: t.u}
		in.startUp(t)
		start = len(in.log)
		for i, o := range append(slices.Clip(before), t) {
			if i > 0 {
				in.failed, in.check = false, checkUnknown
			}
			in.test, in.fr = o, &frame{own: o, u: o.u}
			in.runTest(o)
		}
	}()
	tainted := func() (ids []string) {
		for id, c := range in.globals {
			if deepTaint(c.v) {
				ids = append(ids, id)
			}
		}
		return ids
	}
	in.dirty = tainted()
	seen := map[*cell]bool{}
	for _, e := range in.log[start:] {
		_, entries := e.old.ref.(*mapData)
		if !seen[e.c] && (entries || equal(e.c.v, e.old, false, 3) != yes) {
			e.c.v.taint = true // here it means only that the test left it different
		}
		seen[e.c] = true
	}
	in.left = tainted()
	in.globals, in.log = nil, nil // only what was seen is needed from here on
	if verbose && old == nil {
		if in.failed {
			fmt.Fprintf(os.Stderr, "FAILAT %s %v\n", t.decl.Name.Name, in.failAt)
		}
		fmt.Fprintf(os.Stderr, "%s steps=%d failed=%v first=%v: %s\n", t.decl.Name.Name, in.steps, in.failed, in.first, strings.Join(sortedKeys(in.why), "; "))
	}
	return in
}

// seenElsewhere says whether a test leaves a package variable in a state that
// depends on the change while a later test of the package reads it.
func (w *walker) seenElsewhere(old *interp, t *fn, tests []*fn) bool {
	for _, id := range old.dirty {
		for _, o := range tests {
			if o != t && pkgPath(o) == pkgPath(t) && w.g.reach(o.id)[id] {
				return true
			}
		}
	}
	return false
}

// disturbed says whether t reads a package variable that another test of its
// package leaves in a state t alone does not meet.
func (w *walker) disturbed(t *fn, tests []*fn) bool {
	reads := w.g.reach(t.id)
	for _, o := range tests {
		if o == t || pkgPath(o) != pkgPath(t) {
			continue
		}
		for id := range w.g.reach(o.id) {
			if n := w.g.fns[id]; n != nil && !reads[id] {
				for v := range n.refs {
					if !reads[v] || w.g.vars[v] == nil {
						continue
					}
					if contains(w.leaves(o), v) {
						return true
					}
				}
			}
		}
	}
	return false
}

// leaves lists the package variables that a test leaves different.
func (w *walker) leaves(t *fn) []string {
	if _, ok := w.left[t]; !ok {
		w.left[t] = w.walk(t, nil).left
	}
	return w.left[t]
}

// staysSeen says whether t still fails with the old version once the tests
// before it have run, as one of them may leave what makes it pass. olds are the
// tests it may matter to, with nil for one not walked yet; the rest do the same
// with both versions.
func (w *walker) staysSeen(t *fn, tests []*fn, old *site, olds map[*fn]*interp) bool {
	fs, reads := w.g.p.fset, w.g.reach(t.id)
	at := fs.Position(t.decl.Pos())
	var before []*fn
	for _, o := range tests {
		p, reach := fs.Position(o.decl.Pos()), w.g.reach(o.id)
		if pkgPath(o) != pkgPath(t) || p.Filename > at.Filename || p.Filename == at.Filename && p.Offset >= at.Offset {
			continue
		}
		// What o may change and t may read.
		shared := map[string]bool{}
		for v, by := range w.g.setters() {
			if reads[v] && slices.ContainsFunc(by, func(id string) bool { return reach[id] }) {
				shared[v] = true
			}
		}
		if len(shared) == 0 {
			continue
		}
		left := w.leaves(o)
		if in, ok := olds[o]; ok {
			if in == nil {
				in = w.walk(o, old)
			}
			left = in.left
		}
		if slices.ContainsFunc(left, func(v string) bool { return shared[v] }) {
			before = append(before, o)
		}
	}
	if before == nil {
		return true
	}
	slices.SortFunc(before, func(a, b *fn) int {
		p, q := fs.Position(a.decl.Pos()), fs.Position(b.decl.Pos())
		return cmp.Or(strings.Compare(p.Filename, q.Filename), p.Offset-q.Offset)
	})
	in := w.walk(t, old, before...)
	return in.failed && !in.aborted && !in.wild
}

func pkgPath(t *fn) string { return strings.SplitN(t.id, "::", 2)[0] }

// startUp runs what a test program does before its first test: variables whose
// initialiser may change other state, then init functions, one package after
// another with dependencies first and in file order, and then TestMain.
func (in *interp) startUp(t *fn) {
	g := in.g
	for _, path := range g.linked(t.u.path) {
		for _, id := range g.inits[path] {
			n := g.vars[id]
			if n == nil || !g.ordered(n) {
				continue
			}
			named := false
			for _, name := range n.spec.Names {
				v, _ := n.u.info.Defs[name].(*types.Var)
				named = in.global(v) != nil || named
			}
			if !named {
				in.inFrame(&frame{own: n, u: n.u}, func() ctl {
					in.evalList(n.spec.Values, len(n.spec.Names), newEnv(nil))
					return cNext
				})
			}
		}
		for _, id := range g.inits[path] {
			if n := g.fns[id]; n != nil && in.guard(func() ctl {
				in.invoke(n, n.u, n.decl.Type, nil, n.decl.Body, nil, nil, nil, n.obj.Type().(*types.Signature))
				return cNext
			}) == cPanic {
				in.mayFail = true
			}
		}
	}
	if n := g.fns[g.mainOf[strings.TrimSuffix(t.u.path, "_test")]]; n != nil {
		sig := n.obj.Type().(*types.Signature)
		in.exits, in.starting = false, n
		c := in.guard(func() ctl {
			in.invoke(n, n.u, n.decl.Type, nil, n.decl.Body, nil, nil, []val{{k: kUnknown, t: sig.Params().At(0).Type(), nn: true}}, sig)
			return cNext
		})
		in.starting = nil
		in.mayStop = in.exits || in.ran && c == cNext // it returned on a path without running them
		if !in.ran && c != cNext && !in.mayStop {
			in.unsupported("a TestMain that was not followed to its tests")
			in.mayFail = true
		}
		in.ran, in.failed, in.sawFail = false, false, false
	}
}

func (in *interp) exampleOutput(t *fn) {
	want, unordered := "", false
	for _, cg := range t.file.Comments {
		if cg.Pos() > t.decl.Body.Pos() && cg.End() < t.decl.Body.End() {
			s := strings.TrimSpace(cg.Text())
			l := strings.ToLower(s)
			if strings.HasPrefix(l, "output:") {
				want = s[len("output:"):]
			} else if strings.HasPrefix(l, "unordered output:") {
				want, unordered = s[len("unordered output:"):], true
			}
		}
	}
	got, ok := in.stdout.v.asStr()
	if !ok || unordered {
		if in.stdout.v.taint {
			in.mayFail = true
		}
		return
	}
	if strings.TrimSpace(got) != strings.TrimSpace(want) {
		in.check = max(in.check, checkExact)
		in.failed = true
	}
}

// lossOf names what made the walk lose track of code that may run owner, or
// is empty when nothing did.
func (w *walker) lossOf(in *interp, s *site, taken map[string]map[string]bool) string {
	owner := s.owner.id
	sigs := map[string]bool{}
	hit := func(id string) bool { return id == owner || w.g.reach(id)[owner] }
	for id := range in.lost {
		if hit(id) {
			return id
		}
	}
	for name := range in.lostDyn {
		for _, m := range w.g.byName[name] {
			if hit(m.id) {
				return "any " + name
			}
		}
		// A function type with this method, such as http.HandlerFunc, runs
		// whatever function was converted to it.
		for sig := range w.g.funcMeth[name] {
			sigs[sig] = true
		}
	}
	for sig := range in.lostSig {
		sigs[sig] = true
	}
	if len(sigs) > 0 {
		sigs["*"] = true
	}
	for key, ids := range taken {
		if !sigs[key] && !in.lostSig["*"] {
			continue
		}
		for id := range ids {
			if hit(id) {
				return id + " through " + key
			}
		}
	}
	return ""
}

// takenFuncs indexes functions and closures that are used as values.
func (w *walker) takenFuncs() map[string]map[string]bool {
	out := map[string]map[string]bool{}
	add := func(t types.Type, id string) {
		s, ok := t.Underlying().(*types.Signature)
		if !ok || id == "" {
			return
		}
		k := sigKey(s)
		if out[k] == nil {
			out[k] = map[string]bool{}
		}
		out[k][id] = true
	}
	each := func(n *fn, root ast.Node) {
		called := map[ast.Expr]bool{}
		ast.Inspect(root, func(x ast.Node) bool {
			switch x := x.(type) {
			case *ast.CallExpr:
				called[ast.Unparen(x.Fun)] = true
			case *ast.FuncLit:
				if tv, ok := n.u.info.Types[x]; ok && !called[x] {
					add(tv.Type, n.id)
				}
			case *ast.SelectorExpr:
				if f, ok := n.u.info.Uses[x.Sel].(*types.Func); ok && !called[x] {
					if tv, ok := n.u.info.Types[x]; ok { // a method expression takes its receiver first
						add(tv.Type, funcID(f))
					}
					add(f.Type(), funcID(f))
				}
				called[x.Sel] = true
			case *ast.Ident:
				if f, ok := n.u.info.Uses[x].(*types.Func); ok && !called[x] {
					add(f.Type(), funcID(f))
				}
			}
			return true
		})
	}
	for _, n := range w.g.fns {
		each(n, n.decl)
	}
	for _, n := range w.g.vars {
		for _, d := range n.file.Decls {
			if gd, ok := d.(*ast.GenDecl); ok && gd.Tok == token.VAR {
				each(n, gd)
			}
		}
	}
	return out
}

func (w *walker) rel(file string) string {
	if r, err := filepath.Rel(w.root, file); err == nil {
		return filepath.ToSlash(r)
	}
	return filepath.ToSlash(file)
}

func (w *walker) verdicts(sites []*site, tests []*fn) []change {
	if len(sites) == 0 {
		return nil
	}
	for _, t := range tests {
		if w.late = w.late || time.Now().After(w.deadline); w.late {
			break
		}
		w.g.reach(t.id) // kept, and the one long step that is not a walk
	}
	if w.late {
		var out []change
		for _, s := range sites {
			out = append(out, w.verdict(s, nil, nil, nil))
		}
		return out
	}
	taken := w.takenFuncs()
	owners := map[string]bool{}
	for _, s := range sites {
		owners[s.owner.id] = true
	}
	runs := map[*fn]*interp{}
	// The most direct tests first: they are the cheapest and the likeliest to
	// settle a change.
	order := append([]*fn{}, tests...)
	sort.SliceStable(order, func(i, j int) bool { return len(w.g.reach(order[i].id)) < len(w.g.reach(order[j].id)) })
	unresolved := map[string]bool{}
	for _, t := range order {
		r := w.g.reach(t.id)
		var mine []string
		for o := range owners {
			if r[o] {
				mine = append(mine, o)
			}
		}
		if len(mine) == 0 || w.budget <= 0 || time.Now().After(w.deadline) {
			continue
		}
		in := w.walk(t, nil)
		runs[t], w.left[t] = in, in.left
		w.budget -= in.steps
		if in.aborted || in.wild {
			// A gap needs every reaching test followed, so once one is lost
			// for every owner the rest can only confirm that a check exists.
			for _, o := range mine {
				unresolved[o] = true
			}
			if len(unresolved) == len(owners) {
				w.budget = min(w.budget, lostSteps)
			}
		}
	}
	var out []change
	for _, s := range sites {
		out = append(out, w.verdict(s, tests, runs, taken))
	}
	w.agree(sites, out, tests, runs)
	return out
}

// agree withdraws answers about single changes that do not hold when several are
// put back: a check of a sum notices each of two numbers that balance, and a
// check that one of two flags is set notices neither alone.
func (w *walker) agree(sites []*site, out []change, tests []*fn, runs map[*fn]*interp) {
	var all, gaps []*site
	var seen, unseen, doubt []*change
	for i, s := range sites {
		if s.newFn || s.old == nil && s.olds == nil && s.kind != siteNewCond && (s.kind != siteNewStmt || !removable(s.node)) {
			continue // it cannot be put back
		}
		all = append(all, s)
		if gap(out[i].Verdict) && out[i].Verdict != "boundary_not_used" {
			gaps, unseen = append(gaps, s), append(unseen, &out[i])
		} else if out[i].Verdict != "unknown" && !s.rewrote && !s.beside { // verdict compared those with the whole old function
			seen = append(seen, &out[i])
		}
	}
	if len(seen) > 0 && len(all) > 1 {
		fails, _ := w.putBackAll(all, tests, runs)
		for _, c := range seen {
			if !slices.ContainsFunc(c.Tests, func(t testObs) bool { return t.Sees && fails[t.Package+" "+t.Test] }) {
				doubt = append(doubt, c)
			}
		}
	}
	if len(gaps) > 1 {
		if fails, may := w.putBackAll(gaps, tests, runs); len(fails) > 0 || may {
			doubt = append(doubt, unseen...)
		}
	}
	for _, c := range doubt {
		c.Verdict, c.Reason, c.Missing, c.TakenNames = "unknown", "changes_act_together", nil, nil
		c.tidy()
	}
}

// putBackAll walks the tests with the old versions of several sites in place.
// It gives the tests that surely fail then, and says whether one may.
func (w *walker) putBackAll(sites []*site, tests []*fn, runs map[*fn]*interp) (fails map[string]bool, may bool) {
	fails = map[string]bool{}
	for _, t := range tests {
		in := runs[t]
		if in == nil || in.failed || in.aborted || in.wild || in.mayStop || !slices.ContainsFunc(sites, func(s *site) bool { return w.g.reach(t.id)[s.owner.id] }) {
			continue
		}
		old := w.walk(t, &site{kind: siteValue, owner: sites[0].owner, group: sites})
		if old.hits == 0 && !old.aborted {
			continue // it reached none of them
		}
		if old.failed && !old.aborted && !old.wild {
			fails[w.rel(filepath.Dir(w.g.p.fset.Position(t.decl.Pos()).Filename))+" "+t.decl.Name.Name] = true
		}
		may = may || old.mayFail || old.leak || old.effects != in.effects || old.aborted || old.wild
	}
	return fails, may
}

// tidy keeps the notes about checks to the answers they belong to.
func (c *change) tidy() {
	for i := range c.Tests {
		if c.Verdict != "observed" {
			c.Tests[i].Check = ""
		}
		if c.Verdict == "unknown" {
			c.Tests[i].Sees = false
		}
	}
}

func (w *walker) verdict(s *site, tests []*fn, runs map[*fn]*interp, taken map[string]map[string]bool) change {
	fs := w.g.p.fset
	pos := fs.Position(s.node.Pos())
	o := s.owner
	c := change{
		File: w.rel(pos.Filename), Line: s.line, EndLine: s.end, Column: pos.Column, Offset: pos.Offset, EndOffset: fs.Position(s.node.End()).Offset, Package: o.u.path,
		PkgDir: w.rel(filepath.Dir(pos.Filename)), Owner: strings.SplitN(o.id, "::", 2)[1], OwnerKind: "function",
		OwnerLine: fs.Position(o.decl.Pos()).Line, Exported: o.decl.Name.IsExported(), NewOwner: s.newFn, Kind: s.kind, Tests: []testObs{},
	}
	if o.decl.Recv != nil {
		c.OwnerKind = "method"
	}
	if v, ok := strings.CutPrefix(c.Owner, "var "); ok {
		c.Owner, c.OwnerKind = v, "variable"
	}
	if i := strings.Index(c.Owner, "@"); i > 0 {
		c.Owner = c.Owner[:i]
	}
	switch n := s.node.(type) {
	case *ast.CaseClause:
		var xs []string
		for _, x := range n.List {
			xs = append(xs, oneLine(text(fs, x)))
		}
		c.New = "case " + strings.Join(xs, ", ")
		if n.List == nil {
			c.New = "default"
		}
		c.EndLine = c.Line
	default:
		c.New = clip(s.named(oneLine(text(fs, n))))
	}
	if s.old != nil {
		c.Old = clip(s.named(oneLine(text(token.NewFileSet(), s.old))))
		if verbose {
			c.OldSource = text(token.NewFileSet(), s.old)
		}
	}
	if s.olds != nil {
		var xs []string
		for _, x := range s.olds {
			xs = append(xs, oneLine(text(token.NewFileSet(), x)))
		}
		c.Old = clip("return " + strings.Join(xs, ", "))
		if verbose {
			c.OldSource = "return " + strings.Join(xs, ", ")
		}
	}
	nearest := 0
	if x, ok := s.node.(ast.Expr); ok {
		if tv, ok := o.u.info.Types[x]; ok && tv.Type != nil {
			c.ValueType = types.TypeString(tv.Type, types.RelativeTo(o.u.pkg))
			if types.Implements(tv.Type, types.Universe.Lookup("error").Type().Underlying().(*types.Interface)) {
				c.ValueType = "error"
			}
		}
		c.Wording = s.old != nil && wordingOnly(text(fs, x), text(token.NewFileSet(), s.old))
	}
	if w.late {
		c.Verdict, c.Reason = "unknown", "budget"
		return c
	}
	var unsure []string
	reached, differs, observed := false, false, false
	matters := false // whether the owner surely or perhaps gave another result somewhere
	var noticed []*fn
	olds := map[*fn]*interp{}
	putBack := func(t *fn) *interp {
		olds[t] = w.walk(t, s)
		return olds[t]
	}
	for _, t := range tests {
		if !w.g.reach(t.id)[o.id] {
			continue
		}
		c.Reaching++
		tp := fs.Position(t.decl.Pos())
		if n := len(w.g.reach(t.id)); c.Nearest == nil || n < nearest {
			nearest = n
			c.Nearest = &testObs{Test: t.decl.Name.Name, File: w.rel(tp.Filename), Line: tp.Line, Package: w.rel(filepath.Dir(tp.Filename)), Direct: callsDirectly(t, o.id), Asserts: w.g.canFail(t.id)}
		}
		if w.g.p.unbuildable(t.u.path) {
			unsure = append(unsure, faultType)
			continue
		}
		base := testObs{Test: t.decl.Name.Name, File: w.rel(tp.Filename), Line: tp.Line, Package: w.rel(filepath.Dir(tp.Filename)), Direct: callsDirectly(t, o.id), Asserts: w.g.canFail(t.id)}
		in := runs[t]
		if in == nil {
			unsure = append(unsure, "budget")
			continue
		}
		if t.u.lacks {
			unsure = append(unsure, faultModule)
		}
		if in.mayStop {
			unsure = append(unsure, "test_may_not_run")
			continue
		}
		if in.aborted {
			switch {
			case in.beyond:
				unsure = append(unsure, "unsupported_feature")
			case in.late:
				unsure = append(unsure, "budget")
			default:
				unsure = append(unsure, "too_large_to_follow")
			}
			continue
		}
		if in.failed {
			// A test that fails now and passes with the old behavior sees the
			// change, but says nothing about what guards the new code. One that
			// fails either way was not followed right.
			if len(in.obs[s]) > 0 {
				if old := putBack(t); !old.failed && !old.mayFail && !old.leak && old.effects == in.effects && !old.aborted && !old.wild {
					unsure = append(unsure, "test_fails_now")
					continue
				}
			}
			unsure = append(unsure, "test_not_followed_exactly")
			continue
		}
		if in.wild {
			if in.beyond {
				unsure = append(unsure, "unsupported_feature")
				continue
			}
			unsure = append(unsure, "unknown_reference_written")
			continue
		}
		if hasCorpus(t, tp.Filename) {
			unsure = append(unsure, "fuzz_corpus_not_read")
		}
		if w.lossOf(in, s, taken) != "" {
			if verbose {
				fmt.Fprintf(os.Stderr, "LOSES %s %s: %s\n", c.Owner, t.decl.Name.Name, w.lossOf(in, s, taken))
			}
			unsure = append(unsure, "called_from_code_not_read")
			continue
		}
		if len(in.obs[s]) == 0 {
			continue
		}
		reached = true
		anyDiff, known, shown := false, true, false
		seen := map[string]bool{}
		for _, ob := range in.obs[s] {
			row := base
			row.Reaches, row.Case = true, ob.kase
			eq := ob.same
			if eq == maybe {
				known = false
			}
			row.Differs = eq == no
			anyDiff = anyDiff || eq == no
			row.Values = showOperands(ob.operands)
			key := row.Case + row.Values
			if !seen[key] && (len(c.Tests) < 40 || row.Differs && !shown) {
				seen[key], shown = true, shown || row.Differs
				c.Tests = append(c.Tests, row)
			}
		}
		if !known {
			olds[t] = nil
			unsure = append(unsure, "input_value_unknown")
			continue
		}
		if !anyDiff {
			if runsCode(o.u.info, s.old) || runsCode(o.u.info, s.olds...) || s.old != nil && runsCode(o.u.info, s.node.(ast.Expr)) { // the same value, but perhaps not the same effects
				switch old := putBack(t); {
				case old.failed:
					differs, observed = true, true
					noticed = append(noticed, t)
					c.vouch(base, in.obs[s], old)
				case old.mayFail || old.leak || old.effects != in.effects || old.aborted || old.wild:
					unsure = append(unsure, "effect_not_followed")
				}
			}
			continue
		}
		differs = true
		old := putBack(t)
		matters = matters || !sameResults(in.results[o], old.results[o])
		switch {
		case old.failed:
			observed = true
			noticed = append(noticed, t)
			c.vouch(base, in.obs[s], old)
		case old.mayFail || old.leak || old.effects != in.effects || old.aborted || old.wild:
			unsure = append(unsure, "effect_not_followed")
		case w.seenElsewhere(old, t, tests):
			unsure = append(unsure, "effect_not_followed")
		case s.newFn:
			// A new function had no earlier behaviour to fall back to, so
			// what happens without this line is only a guess.
			unsure = append(unsure, "new_function_effect")
		}
	}
	if c.Reaching == 0 {
		for _, t := range tests {
			if fs.Position(t.decl.Pos()).Filename != "" && t.u.pkg.Path() == o.u.pkg.Path() {
				tp := fs.Position(t.decl.Pos())
				c.Nearest = &testObs{Test: t.decl.Name.Name, File: w.rel(tp.Filename), Line: tp.Line, Package: w.rel(filepath.Dir(tp.Filename))}
				break
			}
		}
	}
	if observed && !slices.ContainsFunc(noticed, func(t *fn) bool { return w.staysSeen(t, tests, s, olds) }) {
		// What an earlier test leaves behind may let these pass after all.
		observed = false
		unsure = append(unsure, "tests_share_state")
	}
	if s.kind == siteNewStmt && !observed && c.Reaching > 0 && reached && !removable(s.node) {
		// Taking a definition or a return away does not give a program anyone
		// had before, so its effect says nothing.
		unsure = append(unsure, "change_not_evaluated")
	}
	if verbose {
		fmt.Fprintf(os.Stderr, "SITE %s:%d reached=%v differs=%v observed=%v %v\n", c.File, c.Line, reached, differs, observed, unsure)
	}
	// Tests that this build leaves out may use inputs and checks not seen here.
	unseen := w.g.reachedFromLeftOut(o.id)
	if unseen != "" {
		unsure = append(unsure, unseen)
	}
	switch {
	case c.Reaching == 0 && len(w.g.p.faults) > 0:
		// Code that does not type-check may hide a call.
		c.Verdict, c.Reason = "unknown", w.g.p.faults[sortedKeys(w.g.p.faults)[0]].Kind
	case c.Reaching == 0 && unseen != "":
		c.Verdict, c.Reason = "unknown", unseen
	case c.Reaching == 0:
		c.Verdict = "no_test_reaches"
	case observed:
		c.Verdict = "observed"
		if len(unsure) == 0 {
			if m := w.boundary(s, runs); m != nil {
				c.Verdict, c.Missing = "boundary_not_used", m
			}
		}
	case s.kind == siteOpaque:
		c.Verdict, c.Reason = "unknown", "change_not_evaluated"
	case len(unsure) > 0:
		c.Verdict, c.Reason = "unknown", slices.MinFunc(unsure, func(a, b string) int {
			return cmp.Or(doubtRank(a)-doubtRank(b), strings.Compare(a, b))
		})
	case !reached:
		c.Verdict = "no_input_reaches"
	case !differs:
		c.Verdict = "no_input_differs"
	default:
		c.Verdict = "not_observed"
	}
	if c.Verdict == "no_input_differs" || c.Verdict == "no_input_reaches" {
		c.Missing = w.suggest(s, c.Tests)
		if c.Verdict == "no_input_differs" && c.Missing == nil {
			// Without an input on which the versions disagree, the change may
			// be a refactoring that no test could notice.
			c.Verdict, c.Reason = "unknown", "may_be_equivalent"
		}
	}
	if (c.Verdict == "no_input_differs" || c.Verdict == "boundary_not_used") && sameAtLimit(s, fs) {
		// Both sides of the comparison do the same at the limit, as in a
		// clamp, so no test could tell them apart.
		if c.Verdict == "boundary_not_used" {
			c.Verdict, c.Missing = "observed", nil
		} else {
			c.Verdict, c.Reason, c.Missing = "unknown", "may_be_equivalent", nil
		}
	}
	if c.Verdict == "not_observed" && neighbours(s, fs) && (sameAtLimit(s, fs) || !matters && resultOnly(o)) {
		// The versions part only where both sides of a comparison are equal, and
		// there they do the same.
		c.Verdict, c.Reason = "unknown", "may_be_equivalent"
	}
	if (s.rewrote || s.beside && observed) && reached && c.Verdict != "unknown" && !(observed && w.bodySeen(s, tests, runs)) {
		// Without this line the function is not what it was before, so what
		// a test makes of that counts only if it notices the old one too.
		c.Verdict, c.Reason, c.Missing = "unknown", "change_not_evaluated", nil
		c.rewritten = true
	}
	if gap(c.Verdict) && slices.ContainsFunc(tests, func(t *fn) bool { return w.g.reach(t.id)[o.id] && w.disturbed(t, tests) }) {
		c.Verdict, c.Reason, c.Missing = "unknown", "tests_share_state", nil
	}
	if gap(c.Verdict) && w.g.linkname {
		c.Verdict, c.Reason, c.Missing = "unknown", "unsupported_feature", nil
	}
	if gap(c.Verdict) && w.started(o.id) {
		if c.Verdict == "boundary_not_used" {
			c.Verdict, c.Missing = "observed", nil
		} else {
			c.Verdict, c.Reason, c.Missing = "unknown", "test_starts_a_program", nil
		}
	}
	if cc, ok := s.node.(*ast.CaseClause); ok && s.kind == siteNewCond && gap(c.Verdict) && sameAsDefault(cc, o.decl.Body, fs) {
		c.Verdict, c.Reason, c.Missing = "unknown", "may_be_equivalent", nil
	}
	c.tidy()
	if gap(c.Verdict) {
		c.TakenNames = w.g.testNames(filepath.Dir(pos.Filename))
	}
	for i := 0; o.obj != nil && i < o.obj.Type().(*types.Signature).Results().Len(); i++ {
		c.Returns = append(c.Returns, types.TypeString(o.obj.Type().(*types.Signature).Results().At(i).Type(), types.RelativeTo(o.u.pkg)))
	}
	return c
}

const (
	leftOutReason   = "tests_left_out_of_build"
	elsewhereReason = "tests_in_another_module"
)

// doubtRank puts the reasons that stand for work not done first, since they
// make the run partial and one reason is all a change carries.
func doubtRank(reason string) int {
	i := slices.Index([]string{faultType, faultModule, "change_not_evaluated", "budget", "too_large_to_follow", leftOutReason, elsewhereReason, "fuzz_corpus_not_read", "unsupported_feature"}, reason)
	if i < 0 {
		return 99
	}
	return i
}

// named writes a changed element of a literal with its key, field or index.
func (s *site) named(x string) string {
	if s.label == "" {
		return x
	}
	return s.label + ": " + x
}

// vouch marks the row of a test that notices the change: the one in which the
// walk with the old behaviour first failed. When the changed code ran outside
// that row, the test is named without one.
func (c *change) vouch(base testObs, seen []obs, old *interp) {
	differs := slices.ContainsFunc(seen, func(o obs) bool { return o.same == no })
	at := slices.IndexFunc(seen, func(o obs) bool {
		return strings.HasPrefix(old.failCase+"/", o.kase+"/") && (o.same == no) == differs
	})
	base.Reaches, base.Differs, base.Sees, base.Check = true, differs, true, checkName(old.check)
	if at < 0 {
		c.Tests = append(c.Tests, base)
		return
	}
	base.Case, base.Values = seen[at].kase, showOperands(seen[at].operands)
	for i := range c.Tests {
		if t := &c.Tests[i]; t.Test == base.Test && t.Package == base.Package && t.Case == base.Case && t.Values == base.Values && t.Differs == differs {
			t.Sees, t.Check = true, base.Check
			return
		}
	}
	c.Tests = append(c.Tests, base)
}

// sameResults says whether two walks surely got the same results from a
// function, call by call.
func sameResults(a, b []val) bool {
	return len(a) == len(b) && len(a) < maxResults && slices.EqualFunc(a, b, func(x, y val) bool { return equal(x, y, true, 8) == yes })
}

// resultOnly says whether a function visibly does nothing but give a result.
func resultOnly(n *fn) bool {
	if n.obj == nil || n.obj.Type().(*types.Signature).Results().Len() == 0 {
		return false
	}
	only := true
	local := func(x ast.Expr) {
		id, ok := x.(*ast.Ident)
		only = only && ok && (id.Name == "_" || n.decl.Pos() <= orNone(n.u.info.ObjectOf(id)) && orNone(n.u.info.ObjectOf(id)) < n.decl.End())
	}
	ast.Inspect(n.decl.Body, func(x ast.Node) bool {
		switch x := x.(type) {
		case *ast.AssignStmt:
			for _, l := range x.Lhs {
				local(l)
			}
		case *ast.IncDecStmt:
			local(x.X)
		case *ast.ExprStmt, *ast.GoStmt, *ast.DeferStmt, *ast.SendStmt:
			only = false
		}
		return only
	})
	return only
}

func orNone(o types.Object) token.Pos {
	if o == nil {
		return token.NoPos
	}
	return o.Pos()
}

// neighbours says whether the only change in a condition is that one comparison
// began or ceased to include its limit, as from `<` to `<=`.
func neighbours(s *site, fs *token.FileSet) bool {
	x, ok := s.node.(ast.Expr)
	if !ok || s.old == nil {
		return false
	}
	is, was := strings.Fields(flat(fs, x)), strings.Fields(flat(token.NewFileSet(), s.old))
	if len(is) != len(was) {
		return false
	}
	apart := 0
	for i := range is {
		if is[i] != was[i] {
			if apart++; strings.TrimSuffix(is[i], "=") != strings.TrimSuffix(was[i], "=") || !contains([]string{"<", "<=", ">", ">="}, is[i]) {
				return false
			}
		}
	}
	return apart == 1
}

// callsDirectly says whether the test's own body, closures included, calls id.
func callsDirectly(t *fn, id string) bool {
	found := false
	ast.Inspect(t.decl.Body, func(n ast.Node) bool {
		if c, ok := n.(*ast.CallExpr); ok {
			f := calledFunc(t.u.info, c)
			found = found || f != nil && funcID(f) == id
		}
		return !found
	})
	return found
}

func clip(s string) string {
	if len(s) > 160 {
		return s[:157] + "..."
	}
	return s
}

// hasCorpus says whether a fuzz test also runs stored inputs, which are not read.
func hasCorpus(t *fn, file string) bool {
	if !strings.HasPrefix(t.decl.Name.Name, "Fuzz") {
		return false
	}
	xs, _ := os.ReadDir(filepath.Join(filepath.Dir(file), "testdata", "fuzz", t.decl.Name.Name))
	return len(xs) > 0
}

// started says whether a test may run owner in a process of its own: a program
// of the module, or the test program again.
func (w *walker) started(owner string) bool {
	if w.apart == nil {
		w.apart = map[string]bool{}
		starts, own := false, map[string]bool{}
		for _, lp := range w.g.p.list { // also tests that are not loaded
			starts = starts || contains(lp.TestImports, "os/exec") || contains(lp.XTestImports, "os/exec")
		}
		for _, t := range w.g.tests() {
			if r := w.g.reach(t.id); r["os/exec::Command"] || r["os/exec::CommandContext"] || r["os::StartProcess"] {
				starts, own[strings.TrimSuffix(t.u.path, "_test")] = true, true
			}
		}
		for id, n := range w.g.fns {
			if starts && n.obj.Pkg().Name() == "main" && id == n.u.path+"::main" || own[strings.TrimSuffix(n.u.path, "_test")] && isTest(n) {
				for r := range w.g.reach(id) {
					w.apart[r] = true
				}
			}
		}
	}
	return w.apart[owner]
}

// bodySeen says whether a test notices when the whole previous version of a
// function is put back.
func (w *walker) bodySeen(s *site, tests []*fn, runs map[*fn]*interp) bool {
	if seen, ok := w.bodies[s.owner]; ok {
		return seen
	}
	typ, ps := *s.was.Type, &ast.FieldList{}
	if s.was.Recv != nil {
		ps.List = append(ps.List, s.was.Recv.List...)
	}
	ps.List = append(ps.List, typ.Params.List...)
	typ.Params = ps
	// A copy, as other sites have old expressions out of this function.
	lit, _ := parser.ParseExpr(text(token.NewFileSet(), &ast.FuncLit{Type: &typ, Body: s.was.Body}))
	old := &site{kind: siteBody, owner: s.owner, node: lit}
	u, seen := s.owner.u, false
	// Its callers are those of today, who may only pass it something more.
	is := *s.owner.decl.Type
	is.Params = &ast.FieldList{List: is.Params.List[:min(len(s.was.Type.Params.List), len(is.Params.List))]}
	if oneLine(text(w.g.p.fset, s.was.Type)) == oneLine(text(w.g.p.fset, &is)) && lit != nil && types.CheckExpr(w.g.p.fset, u.pkg, s.owner.decl.Body.Lbrace, lit, u.info) == nil {
		for _, t := range tests {
			if in := runs[t]; !seen && in != nil && !in.failed && !in.aborted && !in.wild && w.g.reach(t.id)[s.owner.id] {
				b := w.walk(t, old)
				seen = b.failed && !b.aborted && !b.wild
			}
		}
	}
	w.bodies[s.owner] = seen
	return seen
}

func gap(verdict string) bool { return verdict != "observed" && verdict != "unknown" }

// sameAsDefault reports whether a case does what the switch does without it.
func sameAsDefault(cc *ast.CaseClause, body ast.Node, fs *token.FileSet) bool {
	if cc.List == nil {
		return false
	}
	code := func(c *ast.CaseClause) string {
		var xs []string
		for _, s := range c.Body {
			xs = append(xs, oneLine(text(fs, s)))
		}
		return strings.Join(xs, "; ")
	}
	same := false
	ast.Inspect(body, func(n ast.Node) bool {
		b, ok := n.(*ast.BlockStmt)
		if !ok {
			return true
		}
		mine, other := false, ""
		for _, s := range b.List {
			if c, ok := s.(*ast.CaseClause); ok {
				mine = mine || c == cc
				if c.List == nil {
					other = code(c)
				}
			}
		}
		same = same || mine && other == code(cc)
		return true
	})
	return same
}

// sameAtLimit reports whether an if statement on `a OP b` gives the same result
// for a == b whichever way it goes.
func sameAtLimit(s *site, fs *token.FileSet) bool {
	info := s.owner.u.info
	cond, ok := s.node.(*ast.BinaryExpr)
	if !ok || cond.Op != token.LSS && cond.Op != token.LEQ && cond.Op != token.GTR && cond.Op != token.GEQ {
		return false
	}
	a, b := oneLine(text(fs, cond.X)), oneLine(text(fs, cond.Y))
	name, limit := a, info.Types[cond.Y].Value
	if limit == nil {
		name, limit = b, info.Types[cond.X].Value
	}
	// at gives the value of a plain expression at the limit.
	at := func(x ast.Expr) constant.Value {
		if limit == nil {
			return nil
		}
		v, _ := valueAt(x, name, limit, fs, info)
		return v
	}
	zero := func(x ast.Expr) bool {
		t, v := oneLine(text(fs, x)), at(x)
		return t == a && b == "0" || t == b && a == "0" || v != nil && isNumber(v) && constant.Sign(v) == 0
	}
	norm := func(x ast.Expr) string {
		t := oneLine(text(fs, x))
		if sl, ok := x.(*ast.SliceExpr); ok && sl.High != nil && sl.Max == nil && (sl.Low == nil || text(fs, sl.Low) == "0") {
			of, high := oneLine(text(fs, sl.X)), oneLine(text(fs, sl.High))
			if (high == a || high == b) && (a == "len("+of+")" || b == "len("+of+")") {
				return of
			}
		}
		if t == a {
			return b
		}
		return t
	}
	same := func(xs, ys []ast.Expr) bool {
		if len(xs) != len(ys) {
			return false
		}
		for i := range xs {
			x, y := at(xs[i]), at(ys[i])
			if norm(xs[i]) != norm(ys[i]) && (x == nil || y == nil || (x.Kind() != y.Kind() && !(isNumber(x) && isNumber(y))) || !constant.Compare(x, token.EQL, y)) {
				return false
			}
		}
		return true
	}
	result := false
	ast.Inspect(s.owner.decl.Body, func(n ast.Node) bool {
		var list []ast.Stmt
		switch n := n.(type) {
		case *ast.BlockStmt:
			list = n.List
		case *ast.CaseClause:
			list = n.Body
		}
		for i, st := range list {
			f, ok := st.(*ast.IfStmt)
			if !ok || f.Cond != ast.Expr(cond) || len(f.Body.List) != 1 {
				continue
			}
			var other ast.Stmt
			if e, ok := f.Else.(*ast.BlockStmt); ok && len(e.List) == 1 {
				other = e.List[0]
			} else if f.Else == nil && i+1 < len(list) {
				other = list[i+1]
			}
			switch y := f.Body.List[0].(type) {
			case *ast.ReturnStmt:
				if n, ok := other.(*ast.ReturnStmt); ok {
					result = same(y.Results, n.Results)
				}
			case *ast.AssignStmt:
				if f.Else == nil && len(y.Lhs) == 1 {
					// Adding, subtracting or negating nothing.
					u, neg := y.Rhs[0].(*ast.UnaryExpr)
					if (y.Tok == token.ADD_ASSIGN || y.Tok == token.SUB_ASSIGN) && zero(y.Rhs[0]) ||
						y.Tok == token.ASSIGN && neg && u.Op == token.SUB && zero(u.X) && zero(y.Lhs[0]) {
						result = true
						return true
					}
				}
				if y.Tok != token.ASSIGN {
					break
				}
				if n, ok := other.(*ast.AssignStmt); ok && f.Else != nil {
					result = n.Tok == token.ASSIGN && oneLine(text(fs, y.Lhs[0])) == oneLine(text(fs, n.Lhs[0])) && same(y.Rhs, n.Rhs)
				} else if f.Else == nil {
					result = same(y.Lhs, y.Rhs) // assigning what is already there
					if i > 0 && len(y.Lhs) == 1 {
						to := oneLine(text(fs, y.Lhs[0]))
						p, ok := list[i-1].(*ast.AssignStmt)
						result = result || ok && len(p.Lhs) == 1 && (p.Tok == token.ASSIGN || p.Tok == token.DEFINE) && oneLine(text(fs, p.Lhs[0])) == to && !idents(cond)[to] && same(y.Rhs, p.Rhs)
					}
				}
			}
		}
		return true
	})
	return result
}

// boundary finds a comparison with a constant that tests exercise on both
// sides or on one, but never at the constant itself, where `<` and `<=` part.
func (w *walker) boundary(s *site, runs map[*fn]*interp) *missing {
	x, ok := s.node.(ast.Expr)
	if !ok || s.loop {
		return nil
	}
	info, fs := s.owner.u.info, w.g.p.fset
	var found *missing
	ast.Inspect(x, func(n ast.Node) bool {
		b, ok := n.(*ast.BinaryExpr)
		if _, isFunc := n.(*ast.FuncLit); isFunc || found != nil {
			return false
		}
		if !ok || b.Op != token.LSS && b.Op != token.LEQ && b.Op != token.GTR && b.Op != token.GEQ {
			return true
		}
		a, limit := b.X, info.Types[b.Y].Value
		if limit == nil {
			a, limit = b.Y, info.Types[b.X].Value
		}
		if limit == nil || limit.Kind() != constant.Int || info.Types[a].Value != nil {
			return true
		}
		name, seen := oneLine(text(fs, a)), false
		for _, in := range runs {
			if len(in.obs[s]) > 400 {
				return true // not every input was kept
			}
			for _, o := range in.obs[s] {
				v, ok := o.operands[name]
				if !ok || v.k != kConst {
					return true // an input is not known, so nothing can be said
				}
				if constant.Compare(v.c, token.EQL, limit) {
					return true
				}
				seen = true
			}
		}
		if seen {
			found = &missing{Input: name + " == " + limit.ExactString(), Effect: "`" + b.Op.String() + "` and its neighbour give different answers"}
		}
		return true
	})
	return found
}

func showOperands(m map[string]val) string {
	var xs []string
	for _, k := range sortedKeys(m) {
		if s := m[k].show(); s != "?" {
			xs = append(xs, clip(k)+" = "+s)
		}
	}
	return strings.Join(xs, ", ")
}

// suggest names an input for which the old and new condition disagree. It is
// computed by evaluating both versions, never guessed from the operator.
func (w *walker) suggest(s *site, seen []testObs) *missing {
	x, ok := s.node.(ast.Expr)
	if !ok {
		if cc, ok := s.node.(*ast.CaseClause); ok && cc.List != nil {
			return &missing{Input: "an input that selects `case " + oneLine(text(w.g.p.fset, cc.List[0])) + "`", Effect: "branch"}
		}
		return nil
	}
	info := s.owner.u.info
	old := s.old
	if tv, ok := info.Types[x]; !ok || tv.Type == nil || tv.Type.Underlying() != types.Typ[types.Bool] && tv.Type.Underlying() != types.Typ[types.UntypedBool] {
		return nil
	}
	atoms := map[string]constant.Value{}
	var free []ast.Expr
	var collect func(ast.Expr)
	collect = func(x ast.Expr) {
		x = ast.Unparen(x)
		switch y := x.(type) {
		case *ast.BinaryExpr:
			cmp := func(a, b ast.Expr) {
				if tv, ok := info.Types[b]; ok && tv.Value != nil {
					k := oneLine(text(w.g.p.fset, a))
					if _, dup := atoms[k]; !dup {
						atoms[k] = tv.Value
						free = append(free, a)
					}
				}
			}
			switch y.Op {
			case token.LAND, token.LOR:
				collect(y.X)
				collect(y.Y)
			case token.EQL, token.NEQ, token.LSS, token.LEQ, token.GTR, token.GEQ:
				cmp(y.X, y.Y)
				cmp(y.Y, y.X)
			}
		case *ast.UnaryExpr:
			collect(y.X)
		}
	}
	collect(x)
	if old != nil && len(free) != 1 {
		return w.disagree(x, old, s)
	}
	if len(free) == 1 && old != nil {
		name := oneLine(text(w.g.p.fset, free[0]))
		c := atoms[name]
		var cands []constant.Value
		if c.Kind() == constant.Int {
			one := constant.MakeInt64(1)
			cands = []constant.Value{c, constant.BinaryOp(c, token.SUB, one), constant.BinaryOp(c, token.ADD, one)}
		} else {
			cands = []constant.Value{c}
		}
		for _, v := range cands {
			a, ok1 := truth(x, name, v, w.g.p.fset, info)
			b, ok2 := truth(old, name, v, w.g.p.fset, info)
			if ok1 && ok2 && a != b {
				return &missing{Input: name + " == " + v.ExactString(), Effect: fmt.Sprintf("the condition is %v now and was %v before", a, b)}
			}
		}
		return nil
	}
	if s.kind == siteNewCond {
		sawTrue := false
		for _, t := range seen {
			sawTrue = sawTrue || t.Differs
		}
		if !sawTrue {
			return &missing{Input: "an input for which `" + clip(oneLine(text(w.g.p.fset, x))) + "` is true", Effect: "branch"}
		}
	}
	return nil
}

func isNumber(v constant.Value) bool { return v.Kind() == constant.Int || v.Kind() == constant.Float }

// truth evaluates a condition with one operand fixed.
func truth(x ast.Expr, name string, v constant.Value, fs *token.FileSet, info *types.Info) (r bool, ok bool) {
	b, ok := valueAt(x, name, v, fs, info)
	return ok && b.Kind() == constant.Bool && constant.BoolVal(b), ok && b.Kind() == constant.Bool
}

// valueAt evaluates an expression of constants and one operand that is fixed.
func valueAt(x ast.Expr, name string, v constant.Value, fs *token.FileSet, info *types.Info) (r constant.Value, ok bool) {
	defer func() {
		if recover() != nil {
			r, ok = nil, false
		}
	}()
	var ev func(ast.Expr) constant.Value
	ev = func(x ast.Expr) constant.Value {
		x = ast.Unparen(x)
		if tv, ok := info.Types[x]; ok && tv.Value != nil {
			return tv.Value
		}
		if oneLine(text(fs, x)) == name || oneLine(text(token.NewFileSet(), x)) == name {
			return v
		}
		switch y := x.(type) {
		case *ast.BinaryExpr:
			switch y.Op {
			case token.LAND, token.LOR:
				return constant.BinaryOp(ev(y.X), y.Op, ev(y.Y))
			case token.EQL, token.NEQ, token.LSS, token.LEQ, token.GTR, token.GEQ:
				return constant.MakeBool(constant.Compare(ev(y.X), y.Op, ev(y.Y)))
			}
			return constant.BinaryOp(ev(y.X), y.Op, ev(y.Y))
		case *ast.UnaryExpr:
			return constant.UnaryOp(y.Op, ev(y.X), 0)
		}
		panic("unsupported")
	}
	return ev(x), true
}

// disagree looks for facts about the parts of a condition that make the old and
// new versions differ. Comparisons of the same operands rest on one fact, which
// of them is the larger; other parts are compared by their text.
func (w *walker) disagree(x, old ast.Expr, s *site) *missing {
	info := s.owner.u.info
	type part struct {
		a, b string // the operands of a comparison, or its text and nothing
		low  int    // the least fact: -1 when the order of the operands matters
		fact int    // 0 and 1 for false and true, or how a compares to b
	}
	var parts []*part
	var eval func(ast.Expr, *token.FileSet) bool
	eval = func(x ast.Expr, fs *token.FileSet) bool {
		x = ast.Unparen(x)
		if v := info.Types[x].Value; v != nil && v.Kind() == constant.Bool {
			return constant.BoolVal(v)
		}
		p, op, sign := part{a: oneLine(text(fs, x))}, token.ILLEGAL, 1
		switch y := x.(type) {
		case *ast.BinaryExpr:
			switch y.Op {
			case token.LAND, token.LOR:
				a, b := eval(y.X, fs), eval(y.Y, fs) // both, to meet every part
				return a && b || y.Op == token.LOR && (a || b)
			case token.EQL, token.NEQ, token.LSS, token.LEQ, token.GTR, token.GEQ:
				p.a, p.b, op = oneLine(text(fs, y.X)), oneLine(text(fs, y.Y)), y.Op
				if p.a > p.b {
					p.a, p.b, sign = p.b, p.a, -1
				}
				if op != token.EQL && op != token.NEQ {
					p.low = -1
				}
			}
		case *ast.UnaryExpr:
			if y.Op == token.NOT {
				return !eval(y.X, fs)
			}
		}
		i := slices.IndexFunc(parts, func(q *part) bool { return q.a == p.a && q.b == p.b })
		if i < 0 {
			i, parts = len(parts), append(parts, &p)
		}
		parts[i].low = min(parts[i].low, p.low)
		if op == token.ILLEGAL {
			return parts[i].fact == 1
		}
		return constant.Compare(constant.MakeInt64(int64(sign*parts[i].fact)), op, constant.MakeInt64(0))
	}
	eval(old, token.NewFileSet())
	before := len(parts)
	eval(x, w.g.p.fset)
	// A comparison only one side has may still be implied by the other's.
	if len(parts) > 6 || before > 0 && len(parts) > before+1 {
		return nil
	}
	used := map[string]bool{"": true}
	for _, p := range parts {
		if p.b != "" && (used[p.a] || used[p.b]) {
			return nil // facts about one operand may exclude each other
		}
		used[p.a], used[p.b] = true, true
	}
	var try func(i int) *missing
	try = func(i int) *missing {
		if i < len(parts) {
			for parts[i].fact = parts[i].low; parts[i].fact <= 1; parts[i].fact++ {
				if m := try(i + 1); m != nil {
					return m
				}
			}
			return nil
		}
		a, b := eval(x, w.g.p.fset), eval(old, token.NewFileSet())
		if a == b || i == 0 {
			return nil
		}
		var xs []string
		for _, p := range parts {
			t := fmt.Sprintf("`%s` is %v", clip(p.a), p.fact == 1)
			if p.b != "" {
				op := []string{"<", "==", ">"}[p.fact+1]
				if p.fact == 1 && p.low == 0 {
					op = "!="
				}
				t = "`" + clip(p.a+" "+op+" "+p.b) + "`"
			}
			xs = append(xs, t)
		}
		return &missing{Input: "an input for which " + strings.Join(xs, " and "), Effect: fmt.Sprintf("the condition is %v now and was %v before", a, b)}
	}
	return try(0)
}

func removable(n ast.Node) bool {
	switch s := n.(type) {
	case *ast.AssignStmt:
		return s.Tok != token.DEFINE
	case *ast.ExprStmt, *ast.IncDecStmt, *ast.DeferStmt, *ast.SendStmt:
		return true
	}
	return false
}

// wordingOnly reports whether two versions of a message-producing call differ
// only in their string literals.
func wordingOnly(a, b string) bool {
	strip := func(s string) string {
		var out strings.Builder
		var sc scanner.Scanner
		fs := token.NewFileSet()
		sc.Init(fs.AddFile("", fs.Base(), len(s)), []byte(s), func(token.Position, string) {}, 0)
		for {
			_, tok, lit := sc.Scan()
			if tok == token.EOF {
				return out.String()
			}
			if tok == token.STRING {
				lit = "text"
			}
			out.WriteString(tok.String() + lit + " ")
		}
	}
	if strip(a) != strip(b) {
		return false
	}
	for _, m := range []string{"Errorf(", "errors.New(", "errors.Errorf(", "log.", "panic(", "Print", "Wrap("} {
		if strings.Contains(a, m) {
			return true
		}
	}
	return false
}
