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
	Error           *struct{ Err string }
	Incomplete      bool
	EmbedPatterns   []string
	InvalidGoFiles  []string
	IgnoredOtherGo  []string `json:"-"`
	TestEmbedFiles  []string
	CompiledGoFiles []string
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
	leftOut  []leftOut // Go files that this build does not compile
	// faults holds the first error of each package of the module that does not
	// type-check, and broken what of it cannot be built: its import path, or
	// the path with `_test` for its tests.
	faults map[string]limitation
	broken map[string]bool
}

const (
	faultType   = "go_package_does_not_type_check"
	faultModule = "go_dependency_missing"
)

const listFields = "ImportPath,Dir,Name,Export,ForTest,Standard,DepOnly,Module,GoFiles,CgoFiles,IgnoredGoFiles,TestGoFiles,XTestGoFiles,Imports,TestImports,XTestImports,Error,Incomplete,InvalidGoFiles"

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

func firstLine(s string) string {
	s = strings.TrimSpace(s)
	if i := strings.IndexByte(s, '\n'); i >= 0 {
		s = s[:i]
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
		faults: map[string]limitation{}, broken: map[string]bool{},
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
		return p, nil
	}
	p.findLeftOut(mod)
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
		u := p.check(path, lp, lp.GoFiles, nil, mapImporter{p, nil}, false)
		p.units = append(p.units, u)
	}
	return p, nil
}

// leftOut is a Go file of the module that build tags, cgo, its name or a
// syntax error keep out of this build. What it mentions is all that is known.
type leftOut struct {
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
		src, err := os.ReadFile(path)
		if err != nil {
			return nil
		}
		o := leftOut{test: strings.HasSuffix(name, "_test.go"), names: usedNames(src)}
		lp := pkgs[filepath.Dir(path)]
		f, err := parser.ParseFile(token.NewFileSet(), path, src, parser.ImportsOnly)
		if err != nil {
			o.broken = true
		} else {
			if !o.test && f.Name.Name == "main" && (lp == nil || lp.Name != "main") {
				return nil // a program of its own, such as a generator
			}
			for _, s := range f.Imports {
				o.imports = append(o.imports, strings.Trim(s.Path.Value, "\"`"))
			}
		}
		if lp != nil {
			o.imports = append(o.imports, lp.ImportPath)
		}
		p.leftOut = append(p.leftOut, o)
		return nil
	})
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
}

func (m mapImporter) Import(path string) (*types.Package, error) {
	if path == "unsafe" {
		return types.Unsafe, nil
	}
	if pkg := m.local[path]; pkg != nil {
		return pkg, nil
	}
	if lp := m.p.list[path]; lp != nil {
		if pkg := m.p.base[path]; pkg != nil {
			return pkg, nil
		}
		u := m.p.check(path, lp, lp.GoFiles, nil, mapImporter{m.p, nil}, true)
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
				for _, file := range append(append([]string{}, lp.GoFiles...), lp.CgoFiles...) {
					if rel, err := filepath.Rel(p.root, filepath.Join(lp.Dir, file)); err == nil && lp.Module != nil && lp.Module.Main {
						p.limits[filepath.ToSlash(rel)] = "go_package_does_not_parse"
					}
				}
			}
			if f != nil {
				u.files = append(u.files, f)
				u.isTest[f] = i == 1
			}
		}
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
	at := te.Fset.Position(te.Pos)
	rel, relErr := filepath.Rel(p.root, at.Filename)
	if relErr != nil {
		return
	}
	kind := faultType
	if path, ok := strings.CutPrefix(te.Msg, "could not import "); ok && !strings.HasPrefix(path, lp.Module.Path+"/") {
		kind = faultModule
		u.lacks = true
	} else if u.lacks {
		return // it may come from the package that is missing
	} else {
		p.breaks(lp, at.Filename)
	}
	if _, ok := p.faults[lp.ImportPath+" "+kind]; !ok {
		p.faults[lp.ImportPath+" "+kind] = limitation{File: filepath.ToSlash(rel), Kind: kind, Line: at.Line}
	}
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

func (p *program) checkWithTests(path string) {
	lp := p.list[path]
	u := p.check(path, lp, lp.GoFiles, lp.TestGoFiles, mapImporter{p, nil}, false)
	p.aug[path] = u.pkg
	p.units = append(p.units, u)
	if len(lp.XTestGoFiles) > 0 {
		x := p.check(path+"_test", lp, nil, lp.XTestGoFiles, mapImporter{p, map[string]*types.Package{path: u.pkg}}, false)
		p.units = append(p.units, x)
	}
}
