package main

// Package loading. Facts come from the caller's installed Go toolchain:
// `go list` for package membership and compiled export data for dependencies,
// go/parser and go/types for the packages of the analysed module. Nothing is
// downloaded, no cgo compiler runs, and no analysed code is executed.

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"go/ast"
	"go/importer"
	"go/parser"
	"go/scanner"
	"go/token"
	"go/types"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"sort"
	"strconv"
	"strings"
)

type listModule struct {
	Path      string
	Dir       string
	GoVersion string
	Main      bool
}

type listPackage struct {
	ImportPath      string
	Dir             string
	Name            string
	Export          string
	ForTest         string
	Standard        bool
	DepOnly         bool
	Module          *listModule
	GoFiles         []string
	CgoFiles        []string
	IgnoredGoFiles  []string
	TestGoFiles     []string
	XTestGoFiles    []string
	Imports         []string
	TestImports     []string
	XTestImports    []string
	Error           *struct{ Pos, Err string }
	Incomplete      bool
	InvalidGoFiles  []string
	EmbedFiles      []string
	TestEmbedFiles  []string
	XTestEmbedFiles []string
}

// unit is one type-checked compilation unit: a package together with its
// in-package test files, or an external `_test` package.
type unit struct {
	path   string // import path, with a `_test` suffix for external tests
	files  []*ast.File
	info   *types.Info
	pkg    *types.Package
	isTest map[*ast.File]bool
	errs   int
	lacks  bool // an import is not in the module cache
	broken bool // a file does not parse, which has a limit of its own
}

type program struct {
	fset     *token.FileSet
	root     string
	goBin    string
	env      []string
	list     map[string]*listPackage
	units    []*unit
	base     map[string]*types.Package // non-test view of module packages
	aug      map[string]*types.Package // view including in-package tests
	ext      types.Importer
	exports  map[string]string
	overlay  map[string][]byte
	limits   map[string]string
	goVer    string
	goos     string
	goarch   string
	compiler string
	decls    map[*ast.File]map[string]part
	leftOut  []leftOut       // Go files that this build does not compile
	embedded []string        // files that packages of the module embed
	checking map[string]bool // packages whose import is under way
	// faults holds the first error of each package of the module that does not
	// type-check, and broken what of it cannot be built: its import path, or
	// the path with `_test` for its tests.
	faults map[string]limitation
	broken map[string]bool
}

const (
	faultType   = "go_package_does_not_type_check"
	faultModule = "go_dependency_missing"
	faultCycle  = "go_import_cycle"
)

const listFields = "ImportPath,Dir,Name,Export,ForTest,Standard,DepOnly,Module,GoFiles,CgoFiles,IgnoredGoFiles,TestGoFiles,XTestGoFiles,Imports,TestImports,XTestImports,Error,Incomplete,InvalidGoFiles,EmbedFiles,TestEmbedFiles,XTestEmbedFiles"

// carried are the settings saved with `go env -w` that say where things are.
// The rest, above all GOFLAGS, GOOS, GOARCH and GOEXPERIMENT, would change what
// is built or run a program of the user's choice.
var carried = []string{"GOPATH", "GOMODCACHE", "GOCACHE", "GOTMPDIR", "GOWORK", "GOPRIVATE", "GONOPROXY", "GONOSUMDB", "GOINSECURE"}

func goEnv(ctx context.Context, goBin, root string) []string {
	keep := []string{}
	for _, kv := range os.Environ() {
		k, _, _ := strings.Cut(kv, "=")
		switch strings.ToUpper(k) {
		case "GOPROXY", "GOTOOLCHAIN", "CGO_ENABLED", "GOFLAGS", "GO111MODULE":
			continue
		}
		keep = append(keep, kv)
	}
	keep = append(keep, "GOPROXY=off", "GOTOOLCHAIN=local", "CGO_ENABLED=0", "GOFLAGS=", "GO111MODULE=on")
	cmd := exec.CommandContext(ctx, goBin, append([]string{"env", "-json"}, carried...)...)
	// An experiment this toolchain does not know would stop even this command.
	cmd.Dir, cmd.Env = root, append(slices.Clone(keep), "GOEXPERIMENT=none")
	saved := map[string]string{}
	if text, err := cmd.Output(); err == nil {
		_ = json.Unmarshal(text, &saved) // without them the defaults apply
	}
	keep = append(keep, "GOENV=off")
	for _, k := range carried {
		if saved[k] != "" {
			keep = append(keep, k+"="+saved[k])
		}
	}
	return keep
}

func (p *program) goList(ctx context.Context, args ...string) ([]*listPackage, error) {
	argv := append([]string{"list", "-e", "-json=" + listFields}, args...)
	cmd := exec.CommandContext(ctx, p.goBin, argv...)
	cmd.Dir = p.root
	cmd.Env = p.env
	var out, errb bytes.Buffer
	cmd.Stdout, cmd.Stderr = &out, &errb
	if err := cmd.Run(); err != nil {
		return nil, fmt.Errorf("go list failed: %v: %s", err, firstLine(errb.String()))
	}
	var pkgs []*listPackage
	dec := json.NewDecoder(&out)
	for {
		var lp listPackage
		if err := dec.Decode(&lp); err != nil {
			if errors.Is(err, io.EOF) {
				break
			}
			return nil, fmt.Errorf("go list output: %v", err)
		}
		pkgs = append(pkgs, &lp)
	}
	return pkgs, nil
}

// firstLine shortens a message to its first line, or to two when the first only
// introduces the second.
func firstLine(s string) string {
	first, rest, _ := strings.Cut(strings.TrimSpace(s), "\n")
	s = strings.TrimSpace(first)
	if strings.HasSuffix(s, ":") {
		next, _, _ := strings.Cut(strings.TrimSpace(rest), "\n")
		s += " " + next
	}
	if len(s) > 300 {
		s = s[:300]
	}
	return s
}

// load type-checks the packages that contain changed files and every module
// package whose tests can depend on them.
func load(ctx context.Context, goBin, root string, changed map[string]bool) (*program, error) {
	p := &program{
		fset: token.NewFileSet(), root: root, goBin: goBin, env: goEnv(ctx, goBin, root),
		list: map[string]*listPackage{}, base: map[string]*types.Package{},
		aug: map[string]*types.Package{}, exports: map[string]string{},
		limits: map[string]string{}, decls: map[*ast.File]map[string]part{},
		faults: map[string]limitation{}, broken: map[string]bool{}, checking: map[string]bool{}, embedded: []string{},
	}
	// Old code gets positions from a set of its own. Keeping them all below the
	// new ones lets it be checked as if it stood at some place in the new code.
	p.fset.AddFile("", -1, 1<<26)
	envCmd := exec.CommandContext(ctx, goBin, "env", "GOVERSION", "GOOS", "GOARCH")
	envCmd.Dir, envCmd.Env = root, p.env
	envOut, err := envCmd.Output()
	if err != nil {
		return nil, fmt.Errorf("go env failed: %v", err)
	}
	if f := strings.Fields(string(envOut)); len(f) == 3 {
		p.goVer, p.goos, p.goarch = f[0], f[1], f[2]
	}
	mod, err := p.goList(ctx, "./...")
	if err != nil {
		return nil, err
	}
	byDir := map[string]*listPackage{}
	for _, lp := range mod {
		if lp.Module != nil {
			lp.Module.Main = true // go.work may name the module only in a replace line
		}
		p.list[lp.ImportPath] = lp
		byDir[lp.Dir] = lp
	}
	target := map[string]bool{}
	for file := range changed {
		abs := filepath.Join(root, filepath.FromSlash(file))
		if real, err := filepath.EvalSymlinks(filepath.Dir(abs)); err == nil {
			abs = filepath.Join(real, filepath.Base(abs))
		}
		lp := byDir[filepath.Dir(abs)]
		if lp == nil {
			lp = byDir[filepath.Dir(filepath.Join(root, filepath.FromSlash(file)))]
		}
		if lp == nil {
			p.limits[file] = "go_package_unresolved"
			continue
		}
		name := filepath.Base(abs)
		switch {
		case contains(lp.GoFiles, name) || contains(lp.TestGoFiles, name) || contains(lp.XTestGoFiles, name):
			target[lp.ImportPath] = true
		case contains(lp.CgoFiles, name) || importsC(abs):
			p.limits[file] = "go_cgo_boundary"
		default:
			p.limits[file] = "go_excluded_by_context"
		}
	}
	if len(target) == 0 {
		p.embeds(mod)
		return p, nil
	}
	p.findLeftOut(mod)
	p.findElsewhere(mod)
	// Module packages from which a test can reach a changed package.
	deps := func(lp *listPackage) []string {
		return append(append(append([]string{}, lp.Imports...), lp.TestImports...), lp.XTestImports...)
	}
	reaches := map[string]bool{}
	var visit func(string, map[string]bool) bool
	visit = func(path string, seen map[string]bool) bool {
		if target[path] {
			return true
		}
		if seen[path] {
			return false
		}
		seen[path] = true
		lp := p.list[path]
		if lp == nil {
			return false
		}
		for _, d := range lp.Imports {
			if visit(d, seen) {
				return true
			}
		}
		return false
	}
	for path, lp := range p.list {
		// A program may be what a test starts, so its functions are read too.
		if target[path] || lp.Name == "main" && visit(path, map[string]bool{}) {
			reaches[path] = true
			continue
		}
		for _, d := range deps(lp) {
			if visit(d, map[string]bool{}) {
				reaches[path] = true
				break
			}
		}
	}
	// Everything those packages need: module packages from source, the rest
	// from compiled export data.
	need := map[string]bool{}
	external := map[string]bool{}
	var pull func(path string, tests bool)
	pull = func(path string, tests bool) {
		lp := p.list[path]
		if lp == nil {
			if path != "C" && path != "unsafe" {
				external[path] = true
			}
			return
		}
		key := path
		if tests {
			key += "#t"
		}
		if need[key] {
			return
		}
		need[key] = true
		ds := lp.Imports
		if tests {
			ds = deps(lp)
		}
		for _, d := range ds {
			pull(d, false)
		}
	}
	for path := range reaches {
		pull(path, true)
	}
	for _, lp := range mod {
		if need[lp.ImportPath] || reaches[lp.ImportPath] {
			p.embeds([]*listPackage{lp})
		}
	}
	if len(external) > 0 {
		args := append([]string{"-deps", "-export", "--"}, sortedKeys(external)...)
		dl, err := p.goList(ctx, args...)
		if err != nil {
			return nil, err
		}
		for _, lp := range dl {
			if lp.Export != "" {
				p.exports[lp.ImportPath] = lp.Export
			}
		}
		// Third-party packages are read from the module cache, so calls that
		// go through them and back into the module are followed. Assertion
		// libraries are modelled, and the standard library stays opaque.
		for _, lp := range dl {
			if !lp.Standard && lp.Module != nil && len(lp.CgoFiles) == 0 && lp.Error == nil && !modelled(lp.Module.Path) {
				p.list[lp.ImportPath] = lp
				need[lp.ImportPath] = true
			}
		}
	}
	p.ext = importer.ForCompiler(p.fset, "gc", func(path string) (io.ReadCloser, error) {
		f, ok := p.exports[path]
		if !ok {
			return nil, fmt.Errorf("no export data for %s", path)
		}
		return os.Open(f)
	})
	for _, path := range sortedKeys(reaches) {
		p.checkWithTests(path)
	}
	// Bodies of module packages that tests only pass through.
	for _, path := range sortedKeys(need) {
		if strings.HasSuffix(path, "#t") || reaches[path] {
			continue
		}
		lp := p.list[path]
		u := p.check(path, lp, lp.GoFiles, nil, mapImporter{p, nil, ""}, false)
		p.units = append(p.units, u)
	}
	return p, nil
}

// embeds notes the files that packages embed, by their path in the module.
func (p *program) embeds(pkgs []*listPackage) {
	for _, lp := range pkgs {
		for _, f := range slices.Concat(lp.EmbedFiles, lp.TestEmbedFiles, lp.XTestEmbedFiles) {
			if rel, err := filepath.Rel(p.root, filepath.Join(lp.Dir, f)); err == nil {
				p.embedded = append(p.embedded, filepath.ToSlash(rel))
			}
		}
	}
	slices.Sort(p.embedded)
	p.embedded = slices.Compact(p.embedded)
}

// leftOut is a Go file that build tags, cgo, its name, a syntax error or a
// module of its own keep out of this build. What it mentions is all that is
// known.
type leftOut struct {
	reason  string
	test    bool
	names   map[string]bool // identifiers it uses
	imports []string        // import paths, its own package included
	broken  bool            // the imports could not be read
}

// findLeftOut looks for such files in every directory of the module, since
// `go list` does not name a package when all its files are left out.
func (p *program) findLeftOut(listed []*listPackage) {
	built, pkgs := map[string]bool{}, map[string]*listPackage{}
	for _, lp := range listed {
		pkgs[lp.Dir] = lp
		for _, set := range [][]string{lp.GoFiles, lp.TestGoFiles, lp.XTestGoFiles} {
			for _, f := range set {
				built[filepath.Join(lp.Dir, f)] = !contains(lp.InvalidGoFiles, f)
			}
		}
	}
	filepath.WalkDir(p.root, func(path string, d os.DirEntry, err error) error {
		if err != nil {
			return nil
		}
		name := d.Name()
		hidden := strings.HasPrefix(name, ".") || strings.HasPrefix(name, "_")
		if d.IsDir() {
			if path == p.root {
				return nil
			}
			_, err := os.Stat(filepath.Join(path, "go.mod"))
			if hidden || name == "vendor" || name == "testdata" || err == nil {
				return filepath.SkipDir
			}
			return nil
		}
		if hidden || !strings.HasSuffix(name, ".go") || built[path] {
			return nil
		}
		o, pkg, ok := outside(path, leftOutReason)
		lp := pkgs[filepath.Dir(path)]
		if !ok || !o.test && pkg == "main" && (lp == nil || lp.Name != "main") {
			return nil // it cannot be read, or is a program of its own such as a generator
		}
		if lp != nil {
			o.imports = append(o.imports, lp.ImportPath)
		}
		p.leftOut = append(p.leftOut, o)
		return nil
	})
}

// outside reads what a file outside this build mentions, and its package name.
func outside(path, reason string) (o leftOut, pkg string, ok bool) {
	src, err := os.ReadFile(path)
	if err != nil {
		return o, "", false
	}
	o = leftOut{reason: reason, test: strings.HasSuffix(path, "_test.go"), names: usedNames(src)}
	f, err := parser.ParseFile(token.NewFileSet(), path, src, parser.ImportsOnly)
	if err != nil {
		o.broken = true
		return o, "", true
	}
	for _, s := range f.Imports {
		o.imports = append(o.imports, strings.Trim(s.Path.Value, "\"`"))
	}
	return o, f.Name.Name, true
}

// findElsewhere looks for tests of this module's code in other modules of the
// repository: those that share a go.work file with it or replace it by its
// directory. A module that uses a published version tests other code.
func (p *program) findElsewhere(listed []*listPackage) {
	self := ""
	for _, lp := range listed {
		if inModule(lp) {
			self = lp.Module.Path
		}
	}
	exists := func(elem ...string) bool { _, err := os.Stat(filepath.Join(elem...)); return err == nil }
	top := p.root
	for d := p.root; ; d = filepath.Dir(d) {
		if exists(d, ".git") {
			top = d
			break
		}
		if d == filepath.Dir(d) {
			break
		}
	}
	replaces := func(fs []string) bool {
		i := slices.Index(fs, "=>")
		return i > 0 && (fs[0] == self || fs[0] == "replace" && i > 1 && fs[1] == self)
	}
	// names says whether a go.mod or go.work file in dir names the directory to.
	names := func(dir, file, to string, line func([]string) bool) bool {
		src, _ := os.ReadFile(filepath.Join(dir, file))
		for _, l := range strings.Split(string(src), "\n") {
			l, _, _ = strings.Cut(l, "//")
			fs := strings.Fields(l)
			if n := len(fs); n > 0 && line(fs) {
				path := filepath.FromSlash(strings.Trim(fs[n-1], "\"`"))
				if !filepath.IsAbs(path) {
					path = filepath.Join(dir, path)
				}
				if filepath.Clean(path) == to {
					return true
				}
			}
		}
		return false
	}
	shared := func(dir string) bool {
		for d := p.root; ; d = filepath.Dir(d) {
			if exists(d, "go.work") {
				any := func([]string) bool { return true }
				return (names(d, "go.work", p.root, any) || names(d, "go.work", p.root, replaces)) && names(d, "go.work", dir, any)
			}
			if d == top || d == filepath.Dir(d) {
				return false
			}
		}
	}
	var found []leftOut
	tests := false
	filepath.WalkDir(top, func(path string, d os.DirEntry, err error) error {
		if err != nil || !d.IsDir() {
			return nil
		}
		if name := d.Name(); path != top && (strings.HasPrefix(name, ".") || name == "vendor" || name == "node_modules") {
			return filepath.SkipDir
		}
		if path == p.root || !exists(path, "go.mod") {
			return nil
		}
		if !names(path, "go.mod", p.root, replaces) && !shared(path) {
			return nil
		}
		filepath.WalkDir(path, func(file string, d os.DirEntry, err error) error {
			switch {
			case err != nil:
			case d.IsDir() && file != path && (exists(file, "go.mod") || d.Name() == "vendor" || d.Name() == "testdata" || strings.HasPrefix(d.Name(), ".")):
				return filepath.SkipDir
			case !d.IsDir() && strings.HasSuffix(file, ".go"):
				if o, _, ok := outside(file, elsewhereReason); ok {
					tests = tests || o.test
					if slices.ContainsFunc(o.imports, func(s string) bool { return s == self || strings.HasPrefix(s, self+"/") }) {
						found = append(found, o)
					}
				}
			}
			return nil
		})
		return nil
	})
	if tests {
		p.leftOut = append(p.leftOut, found...)
	}
}

// usedNames lists the identifiers of a file, except the names of the functions
// it declares.
func usedNames(src []byte) map[string]bool {
	out := map[string]bool{}
	var sc scanner.Scanner
	fs := token.NewFileSet()
	sc.Init(fs.AddFile("", fs.Base(), len(src)), src, func(token.Position, string) {}, 0)
	depth, declaring := 0, false
	for {
		_, tok, lit := sc.Scan()
		switch tok {
		case token.EOF:
			return out
		case token.LBRACE, token.LPAREN:
			depth++
		case token.RBRACE, token.RPAREN:
			depth--
		case token.FUNC:
			declaring = depth == 0
		case token.IDENT:
			if declaring && depth == 0 {
				declaring = false
			} else {
				out[lit] = true
			}
		}
	}
}

// source finds the parsed file with this path among the loaded packages.
func (p *program) source(path string) *ast.File {
	for _, u := range p.units {
		for _, f := range u.files {
			if p.fset.Position(f.Package).Filename == path {
				return f
			}
		}
	}
	return nil
}

// declares reports whether a loaded file of this directory has a declaration.
func (p *program) declares(dir, key string) bool {
	for _, u := range p.units {
		for _, f := range u.files {
			if filepath.Dir(p.fset.Position(f.Package).Filename) != dir {
				continue
			}
			if p.decls[f] == nil {
				p.decls[f] = declsOf(p.fset, f)
			}
			if p.decls[f][key].node != nil {
				return true
			}
		}
	}
	return false
}

func modelled(module string) bool {
	return module == "github.com/stretchr/testify" || module == "github.com/google/go-cmp"
}

func importsC(path string) bool {
	f, err := parser.ParseFile(token.NewFileSet(), path, nil, parser.ImportsOnly)
	if err != nil {
		return false
	}
	for _, s := range f.Imports {
		if s.Path.Value == `"C"` {
			return true
		}
	}
	return false
}

func contains(xs []string, x string) bool {
	for _, y := range xs {
		if x == y {
			return true
		}
	}
	return false
}

func sortedKeys[V any](m map[string]V) []string {
	ks := make([]string, 0, len(m))
	for k := range m {
		ks = append(ks, k)
	}
	sort.Strings(ks)
	return ks
}

type mapImporter struct {
	p     *program
	local map[string]*types.Package
	under string // the package whose external tests import, with its test files
}

func (m mapImporter) Import(path string) (*types.Package, error) {
	if path == "unsafe" {
		return types.Unsafe, nil
	}
	if pkg := m.local[path]; pkg != nil {
		return pkg, nil
	}
	if lp := m.p.list[path]; lp != nil {
		if m.under != "" && m.p.needs(path, m.under, map[string]bool{}) {
			// As `go test` does, build what imports the package under test
			// against the version that has its test files.
			if m.p.checking[path] {
				return nil, errors.New("import cycle not allowed")
			}
			m.p.checking[path] = true
			defer delete(m.p.checking, path)
			u := m.p.check(path, lp, lp.GoFiles, nil, m, true)
			m.local[path] = u.pkg
			return u.pkg, nil
		}
		if pkg := m.p.base[path]; pkg != nil {
			return pkg, nil
		}
		if m.p.checking[path] {
			return nil, errors.New("import cycle not allowed")
		}
		m.p.checking[path] = true
		defer delete(m.p.checking, path)
		u := m.p.check(path, lp, lp.GoFiles, nil, mapImporter{m.p, nil, ""}, true)
		m.p.base[path] = u.pkg
		return u.pkg, nil
	}
	return m.p.ext.Import(path)
}

func (p *program) parse(path string) (*ast.File, error) {
	var src any
	if b, ok := p.overlay[path]; ok {
		src = b
	}
	return parser.ParseFile(p.fset, path, src, parser.ParseComments|parser.SkipObjectResolution)
}

func (p *program) check(path string, lp *listPackage, files, tests []string, imp types.Importer, declsOnly bool) *unit {
	u := &unit{path: path, isTest: map[*ast.File]bool{}}
	for i, set := range [][]string{files, tests} {
		for _, name := range set {
			f, err := p.parse(filepath.Join(lp.Dir, name))
			if err != nil {
				// The test population of this package is not known.
				u.errs++
				u.broken = true
				p.breaks(lp, name)
				for _, file := range append(append([]string{name}, lp.GoFiles...), lp.CgoFiles...) {
					if rel, err := filepath.Rel(p.root, filepath.Join(lp.Dir, file)); err == nil && inModule(lp) {
						p.limits[filepath.ToSlash(rel)] = "go_package_does_not_parse"
					}
				}
				if o, _, ok := outside(filepath.Join(lp.Dir, name), leftOutReason); ok && inModule(lp) {
					o.imports = append(o.imports, lp.ImportPath)
					p.leftOut = append(p.leftOut, o)
				}
			}
			if f != nil {
				u.files = append(u.files, f)
				u.isTest[f] = i == 1
			}
		}
	}
	if inModule(lp) && lp.Error != nil && !u.broken {
		p.unlisted(lp, u.files)
	}
	u.info = &types.Info{
		FileVersions: map[*ast.File]string{},
		Types:        map[ast.Expr]types.TypeAndValue{}, Defs: map[*ast.Ident]types.Object{},
		Uses: map[*ast.Ident]types.Object{}, Selections: map[*ast.SelectorExpr]*types.Selection{},
		Implicits: map[ast.Node]types.Object{}, Instances: map[*ast.Ident]types.Instance{},
	}
	conf := types.Config{
		Importer: imp, IgnoreFuncBodies: declsOnly, FakeImportC: true,
		Error: func(err error) {
			u.errs++
			p.fault(lp, u, err)
		},
		Sizes: types.SizesFor("gc", p.goarch),
	}
	if lp.Module != nil && lp.Module.GoVersion != "" {
		conf.GoVersion = "go" + lp.Module.GoVersion
	}
	u.pkg, _ = conf.Check(path, p.fset, u.files, u.info)
	return u
}

func inModule(lp *listPackage) bool { return lp.Module != nil && lp.Module.Main }

func (p *program) breaks(lp *listPackage, file string) {
	if strings.HasSuffix(file, "_test.go") {
		p.broken[lp.ImportPath+"_test"] = true
	} else {
		p.broken[lp.ImportPath] = true
	}
}

// fault keeps what a type error in a package of the module says about it. A
// package that is only missing from the module cache can be fetched, so it
// does not make the program one that cannot be built.
func (p *program) fault(lp *listPackage, u *unit, err error) {
	var te types.Error
	if !inModule(lp) || !errors.As(err, &te) || u.broken {
		return
	}
	kind := faultType
	if path, ok := strings.CutPrefix(te.Msg, "could not import "); ok && !strings.HasPrefix(path, lp.Module.Path+"/") {
		kind = faultModule
		u.lacks = true
	} else if u.lacks {
		return // it may come from the package that is missing
	} else {
		p.breaks(lp, p.fset.Position(te.Pos).Filename)
		if strings.Contains(te.Msg, "import cycle") {
			kind = faultCycle
		}
	}
	p.addFault(lp, kind, te.Pos)
}

// unlisted keeps an error of `go list` that the type checker does not see, such
// as a //go:embed pattern without files. A missing module is left to it.
func (p *program) unlisted(lp *listPackage, files []*ast.File) {
	for _, s := range []string{"no required module provides", "cannot find module", "missing go.sum entry", "build constraints exclude"} {
		if strings.Contains(lp.Error.Err, s) {
			return
		}
	}
	p.broken[lp.ImportPath] = true
	if strings.Contains(lp.Error.Err, "import cycle") {
		for _, f := range files {
			for _, s := range f.Imports {
				if path := strings.Trim(s.Path.Value, "\"`"); p.needs(path, lp.ImportPath, map[string]bool{}) {
					p.addFault(lp, faultCycle, s.Pos())
					return
				}
			}
		}
	}
	key := lp.ImportPath + " " + faultType
	if _, ok := p.faults[key]; ok {
		return
	}
	at := strings.Split(lp.Error.Pos, ":")
	l := limitation{File: at[0], Kind: faultType}
	if len(at) > 2 {
		l.Line, _ = strconv.Atoi(at[len(at)-2])
		l.File = strings.Join(at[:len(at)-2], ":")
	} else if len(lp.GoFiles) > 0 {
		l.File = lp.GoFiles[0]
	}
	if len(at) <= 2 || filepath.IsAbs(l.File) {
		if !filepath.IsAbs(l.File) {
			l.File = filepath.Join(lp.Dir, l.File)
		}
		l.File, _ = filepath.Rel(p.root, l.File)
	}
	l.File = filepath.ToSlash(l.File)
	p.faults[key] = l
}

// unbuildable says whether the test program of the package with this path, or
// of the one an external test package belongs to, cannot be built.
func (p *program) unbuildable(path string) bool {
	path = strings.TrimSuffix(path, "_test")
	if p.broken[path+"_test"] {
		return true
	}
	seen := map[string]bool{}
	var visit func(string, bool) bool
	visit = func(path string, tests bool) bool {
		lp := p.list[path]
		if lp == nil || seen[path] || !inModule(lp) {
			return false
		}
		seen[path] = true
		if p.broken[path] {
			return true
		}
		next := lp.Imports
		if tests {
			next = slices.Concat(lp.Imports, lp.TestImports, lp.XTestImports)
		}
		return slices.ContainsFunc(next, func(d string) bool { return visit(d, false) })
	}
	return visit(path, true)
}

// checkTests finds what stops `go test` from building the tests of a package
// although the type checker and `go list` say nothing: an embed pattern without
// files, and imports of a program, of the internal directory of another
// package, or of a package that needs the one under test.
func (p *program) checkTests(lp *listPackage, u *unit) {
	inPackage := u.path == lp.ImportPath
	for _, f := range u.files {
		if !inModule(lp) || inPackage && !u.isTest[f] {
			continue
		}
		for _, s := range f.Imports {
			path := strings.Trim(s.Path.Value, "\"`")
			d := p.list[path]
			if d != nil && d.Name == "main" && path != lp.ImportPath || foreign(lp.ImportPath, path) || inPackage && p.needs(path, lp.ImportPath, map[string]bool{}) {
				p.broken[lp.ImportPath+"_test"] = true
				p.addFault(lp, faultType, s.Pos())
			}
		}
		for _, g := range f.Comments {
			for _, c := range g.List {
				if pattern, ok := strings.CutPrefix(c.Text, "//go:embed "); ok && p.fset.Position(c.Pos()).Column == 1 && matchesNothing(lp.Dir, pattern) {
					p.broken[lp.ImportPath+"_test"] = true
					p.addFault(lp, faultType, c.Pos())
				}
			}
		}
	}
}

// addFault keeps the first fault of its kind in a package.
func (p *program) addFault(lp *listPackage, kind string, at token.Pos) {
	pos, key := p.fset.Position(at), lp.ImportPath+" "+kind
	rel, err := filepath.Rel(p.root, pos.Filename)
	if _, ok := p.faults[key]; !ok && err == nil {
		p.faults[key] = limitation{File: filepath.ToSlash(rel), Kind: kind, Line: pos.Line}
	}
}

// foreign says whether path is below an internal directory that a package may
// not import from.
func foreign(from, path string) bool {
	parts := strings.Split(path, "/")
	i := len(parts) - 1
	for i >= 0 && parts[i] != "internal" {
		i--
	}
	parent := strings.Join(parts[:max(i, 0)], "/")
	return i >= 0 && (i == 0 || from != parent && !strings.HasPrefix(from, parent+"/"))
}

// needs says whether importing path brings in the package to.
func (p *program) needs(path, to string, seen map[string]bool) bool {
	lp := p.list[path]
	if path == to || lp == nil || seen[path] {
		return path == to
	}
	seen[path] = true
	return slices.ContainsFunc(lp.Imports, func(d string) bool { return p.needs(d, to, seen) })
}

// matchesNothing says whether a pattern of a //go:embed directive in dir names
// no file. Quoted patterns are not read.
func matchesNothing(dir, patterns string) bool {
	return !strings.ContainsAny(patterns, "\"`") && slices.ContainsFunc(strings.Fields(patterns), func(s string) bool {
		found, _ := filepath.Glob(filepath.Join(dir, strings.TrimPrefix(s, "all:")))
		return len(found) == 0
	})
}

func (p *program) checkWithTests(path string) {
	lp := p.list[path]
	u := p.check(path, lp, lp.GoFiles, lp.TestGoFiles, mapImporter{p, nil, ""}, false)
	p.checkTests(lp, u)
	p.aug[path] = u.pkg
	p.units = append(p.units, u)
	if len(lp.XTestGoFiles) > 0 {
		x := p.check(path+"_test", lp, nil, lp.XTestGoFiles, mapImporter{p, map[string]*types.Package{path: u.pkg}, path}, false)
		p.checkTests(lp, x)
		p.units = append(p.units, x)
	}
}
