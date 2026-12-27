// Command ripr-go-facts is the Go fact producer of ripr. It reads a request on
// standard input and writes a `ripr-go-facts-v1` packet on standard output.
//
// It uses only the standard library and the caller's installed Go toolchain.
// It never downloads a module, runs a test or executes the analysed program.
package main

import (
	"context"
	"encoding/json"
	"fmt"
	"go/ast"
	"go/constant"
	"go/scanner"
	"go/token"
	"go/types"
	"os"
	"path/filepath"
	"runtime/debug"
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
}

type timing struct {
	Load int64 `json:"load"`
	Walk int64 `json:"walk"`
}

type limitation struct {
	File string `json:"file"`
	Kind string `json:"kind"`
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
	out := &packet{Schema: schema, GoVersion: p.goVer, GOOS: p.goos, GOARCH: p.goarch, Limits: []limitation{}, Changes: []change{}}
	for _, f := range sortedKeys(p.limits) {
		out.Limits = append(out.Limits, limitation{f, p.limits[f]})
	}
	g := buildGraph(p)
	out.TimingMS.Load = time.Since(start).Milliseconds()
	tests := g.tests()
	out.TestsTotal = len(tests)
	var sites []*site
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
			out.Limits = append(out.Limits, limitation{f.Path, "go_generated_source"})
			continue
		}
		added := map[int]bool{}
		for _, l := range f.Added {
			added[l] = true
		}
		ss, ok := changedSites(g, abs, previous(src, f), added)
		if !ok {
			out.Limits = append(out.Limits, limitation{f.Path, "go_previous_version_unparsed"})
		}
		sites = append(sites, ss...)
	}
	w := &walker{g: g, sites: map[ast.Node]*site{}, deadline: deadline.Add(-time.Until(deadline) / 10), root: root}
	var kept []*site
	for _, s := range sites {
		for _, x := range s.olds {
			if err := types.CheckExpr(g.p.fset, s.owner.u.pkg, s.node.Pos(), x, s.owner.u.info); err != nil {
				s.kind, s.olds = siteOpaque, nil
				break
			}
		}
		if s.old != nil {
			if err := types.CheckExpr(g.p.fset, s.owner.u.pkg, s.node.Pos(), s.old, s.owner.u.info); err != nil {
				s.kind = siteOpaque
				s.old = nil
			} else if x, ok := s.node.(ast.Expr); ok && folded(g.p.fset, s.owner.u.info, x) == folded(token.NewFileSet(), s.owner.u.info, s.old) {
				continue // only a constant's name changed
			}
		}
		kept = append(kept, s)
		w.sites[s.node] = s
	}
	for _, c := range w.verdicts(kept, tests) {
		out.Changes = append(out.Changes, c)
	}
	out.TimingMS.Walk = time.Since(start).Milliseconds() - out.TimingMS.Load
	return out, nil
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
}

const (
	stepLimit  = 400000   // for one test
	totalSteps = 12000000 // for all tests of one request
	lostSteps  = 2000000  // once no gap can be claimed any more
	heapLimit  = 2 << 30  // bytes; past it a walk gives up instead of the machine
)

// walk evaluates one test, with one site optionally replaced by its previous
// behaviour.
func (w *walker) walk(t *fn, old *site) *interp {
	in := newInterp(w.g, w.sites, stepLimit, w.deadline)
	in.test, in.override, in.inOld = t, old, old != nil
	func() {
		defer func() {
			if r := recover(); r != nil {
				if u, ok := r.(unwind); !ok || u.c == cAbort {
					in.aborted = true
				}
			}
		}()
		in.fr = &frame{own: t, u: t.u}
		// Package initialisation runs before any test.
		reach := w.g.reach(t.id)
		for _, id := range sortedKeys(reach) {
			if n := w.g.fns[id]; n != nil && strings.Contains(id, "::init@") {
				in.guard(func() ctl {
					in.invoke(n, n.u, n.decl.Type, nil, n.decl.Body, nil, nil, nil, n.obj.Type().(*types.Signature))
					return cNext
				})
			}
		}
		var args []val
		if t.decl.Type.Params.NumFields() == 1 {
			args = []val{{k: kT, t: t.obj.Type().(*types.Signature).Params().At(0).Type(), ref: &testV{t.decl.Name.Name}}}
		}
		c := in.guard(func() ctl {
			in.invoke(t, t.u, t.decl.Type, nil, t.decl.Body, nil, nil, args, t.obj.Type().(*types.Signature))
			return cNext
		})
		if c == cPanic {
			if in.maybe == 0 {
				in.failed = true
			}
			in.mayFail = true
		}
		if len(args) == 0 {
			in.exampleOutput(t)
		}
	}()
	in.globals, in.log = nil, nil // only what was seen is needed from here on
	if verbose && old == nil {
		if in.failed {
			fmt.Fprintf(os.Stderr, "FAILAT %s %v\n", t.decl.Name.Name, in.failAt)
		}
		fmt.Fprintf(os.Stderr, "%s steps=%d failed=%v first=%v: %s\n", t.decl.Name.Name, in.steps, in.failed, in.first, strings.Join(sortedKeys(in.why), "; "))
	}
	return in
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
	budget := totalSteps
	unresolved := map[string]bool{}
	for _, t := range order {
		r := w.g.reach(t.id)
		var mine []string
		for o := range owners {
			if r[o] {
				mine = append(mine, o)
			}
		}
		if len(mine) == 0 || budget <= 0 || time.Now().After(w.deadline) {
			continue
		}
		in := w.walk(t, nil)
		runs[t] = in
		budget -= in.steps
		if in.aborted || in.wild {
			// A gap needs every reaching test followed, so once one is lost
			// for every owner the rest can only confirm that a check exists.
			for _, o := range mine {
				unresolved[o] = true
			}
			if len(unresolved) == len(owners) {
				budget = min(budget, lostSteps)
			}
		}
	}
	var out []change
	for _, s := range sites {
		out = append(out, w.verdict(s, tests, runs, taken))
	}
	return out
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
		c.New = clip(oneLine(text(fs, n)))
	}
	if s.old != nil {
		c.Old = clip(oneLine(text(token.NewFileSet(), s.old)))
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
	var unsure []string
	reached, differs, observed := false, false, false
	for _, t := range tests {
		if !w.g.reach(t.id)[o.id] {
			continue
		}
		c.Reaching++
		tp := fs.Position(t.decl.Pos())
		if n := len(w.g.reach(t.id)); c.Nearest == nil || n < nearest {
			nearest = n
			c.Nearest = &testObs{Test: t.decl.Name.Name, File: w.rel(tp.Filename), Line: tp.Line, Package: w.rel(filepath.Dir(tp.Filename))}
		}
		base := testObs{Test: t.decl.Name.Name, File: w.rel(tp.Filename), Line: tp.Line, Package: w.rel(filepath.Dir(tp.Filename))}
		in := runs[t]
		if in == nil {
			unsure = append(unsure, "budget")
			continue
		}
		if in.aborted {
			unsure = append(unsure, "too_large_to_follow")
			continue
		}
		if in.failed {
			// A test that fails now and passes with the old behavior notices
			// the change. One that fails either way was not followed right.
			if len(in.obs[s]) > 0 {
				if old := w.walk(t, s); !old.failed && !old.mayFail && !old.leak && !old.aborted && !old.wild {
					reached, differs, observed = true, true, true
					row := base
					row.Reaches, row.Differs, row.Sees, row.Case = true, true, true, in.obs[s][0].kase
					c.Tests = append(c.Tests, row)
					continue
				}
			}
			unsure = append(unsure, "test_not_followed_exactly")
			continue
		}
		if in.wild {
			unsure = append(unsure, "unknown_reference_written")
			continue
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
		anyDiff, known := false, true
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
			if !seen[key] && len(c.Tests) < 40 {
				seen[key] = true
				c.Tests = append(c.Tests, row)
			}
		}
		if !known {
			unsure = append(unsure, "input_value_unknown")
			continue
		}
		if !anyDiff {
			continue
		}
		differs = true
		old := w.walk(t, s)
		switch {
		case old.failed:
			observed = true
			for i := range c.Tests {
				if c.Tests[i].Test == base.Test && c.Tests[i].Differs {
					c.Tests[i].Sees = true
				}
			}
		case old.mayFail || old.leak || old.aborted || old.wild:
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
	if s.kind == siteNewStmt && !observed && c.Reaching > 0 && reached && !removable(s.node) {
		// Taking a definition or a return away does not give a program anyone
		// had before, so its effect says nothing.
		unsure = append(unsure, "change_not_evaluated")
	}
	if verbose {
		fmt.Fprintf(os.Stderr, "SITE %s:%d reached=%v differs=%v observed=%v %v\n", c.File, c.Line, reached, differs, observed, unsure)
	}
	switch {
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
		sort.Strings(unsure)
		c.Verdict, c.Reason = "unknown", unsure[0]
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
	if cc, ok := s.node.(*ast.CaseClause); ok && s.kind == siteNewCond && gap(c.Verdict) && sameAsDefault(cc, o.decl.Body, fs) {
		c.Verdict, c.Reason, c.Missing = "unknown", "may_be_equivalent", nil
	}
	for i := 0; o.obj != nil && i < o.obj.Type().(*types.Signature).Results().Len(); i++ {
		c.Returns = append(c.Returns, types.TypeString(o.obj.Type().(*types.Signature).Results().At(i).Type(), types.RelativeTo(o.u.pkg)))
	}
	return c
}

func clip(s string) string {
	if len(s) > 160 {
		return s[:157] + "..."
	}
	return s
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
	cond, ok := s.node.(*ast.BinaryExpr)
	if !ok || cond.Op != token.LSS && cond.Op != token.LEQ && cond.Op != token.GTR && cond.Op != token.GEQ {
		return false
	}
	a, b := oneLine(text(fs, cond.X)), oneLine(text(fs, cond.Y))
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
			if norm(xs[i]) != norm(ys[i]) {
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
				if y.Tok != token.ASSIGN {
					break
				}
				if n, ok := other.(*ast.AssignStmt); ok && f.Else != nil {
					result = n.Tok == token.ASSIGN && oneLine(text(fs, y.Lhs[0])) == oneLine(text(fs, n.Lhs[0])) && same(y.Rhs, n.Rhs)
				} else if f.Else == nil {
					result = same(y.Lhs, y.Rhs) // assigning what is already there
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
	if !ok {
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

// truth evaluates a condition with one operand fixed.
func truth(x ast.Expr, name string, v constant.Value, fs *token.FileSet, info *types.Info) (r bool, ok bool) {
	defer func() {
		if recover() != nil {
			ok = false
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
	return constant.BoolVal(ev(x)), true
}

// disagree looks for truth values of the parts of a condition that make the
// old and new versions differ. Parts are compared by their text, so two
// spellings of one comparison count as unrelated and give no answer.
func (w *walker) disagree(x, old ast.Expr, s *site) *missing {
	fs := w.g.p.fset
	var names []string
	var collect func(ast.Expr, *token.FileSet)
	collect = func(x ast.Expr, fs *token.FileSet) {
		x = ast.Unparen(x)
		switch y := x.(type) {
		case *ast.BinaryExpr:
			if y.Op == token.LAND || y.Op == token.LOR {
				collect(y.X, fs)
				collect(y.Y, fs)
				return
			}
		case *ast.UnaryExpr:
			if y.Op == token.NOT {
				collect(y.X, fs)
				return
			}
		}
		n := oneLine(text(fs, x))
		for _, m := range names {
			if m == n {
				return
			}
		}
		names = append(names, n)
	}
	collect(old, token.NewFileSet())
	before := len(names)
	collect(x, fs)
	// A comparison only one side has may still be implied by the other's.
	if len(names) > 6 || before > 0 && len(names) > before+1 {
		return nil
	}
	val := func(x ast.Expr, fs *token.FileSet, bits int) bool {
		var ev func(ast.Expr) bool
		ev = func(x ast.Expr) bool {
			x = ast.Unparen(x)
			switch y := x.(type) {
			case *ast.BinaryExpr:
				if y.Op == token.LAND {
					return ev(y.X) && ev(y.Y)
				}
				if y.Op == token.LOR {
					return ev(y.X) || ev(y.Y)
				}
			case *ast.UnaryExpr:
				if y.Op == token.NOT {
					return !ev(y.X)
				}
			}
			n := oneLine(text(fs, x))
			for i, m := range names {
				if m == n {
					return bits>>i&1 == 1
				}
			}
			return false
		}
		return ev(x)
	}
	for bits := 0; bits < 1<<len(names); bits++ {
		a, b := val(x, fs, bits), val(old, token.NewFileSet(), bits)
		if a == b {
			continue
		}
		var xs []string
		for i, n := range names {
			xs = append(xs, fmt.Sprintf("`%s` is %v", clip(n), bits>>i&1 == 1))
		}
		return &missing{Input: "an input for which " + strings.Join(xs, " and "), Effect: fmt.Sprintf("the condition is %v now and was %v before", a, b)}
	}
	return nil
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
