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
	"go/token"
	"go/types"
	"io"
	"os"
	"os/exec"
	"path/filepath"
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
}

type program struct {
	fset     *token.FileSet
	root     string
	goBin    string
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
}

const listFields = "ImportPath,Dir,Name,Export,ForTest,Standard,DepOnly,Module,GoFiles,CgoFiles,IgnoredGoFiles,TestGoFiles,XTestGoFiles,Imports,TestImports,XTestImports,Error,Incomplete,InvalidGoFiles"

func goEnv() []string {
	keep := []string{}
	for _, kv := range os.Environ() {
		k, _, _ := strings.Cut(kv, "=")
		switch strings.ToUpper(k) {
		case "GOPROXY", "GOTOOLCHAIN", "CGO_ENABLED", "GOFLAGS", "GO111MODULE":
			continue
		}
		keep = append(keep, kv)
	}
	return append(keep, "GOPROXY=off", "GOTOOLCHAIN=local", "CGO_ENABLED=0", "GOFLAGS=", "GO111MODULE=on")
}

func (p *program) goList(ctx context.Context, args ...string) ([]*listPackage, error) {
	argv := append([]string{"list", "-e", "-json=" + listFields}, args...)
	cmd := exec.CommandContext(ctx, p.goBin, argv...)
	cmd.Dir = p.root
	cmd.Env = goEnv()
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
		fset: token.NewFileSet(), root: root, goBin: goBin,
		list: map[string]*listPackage{}, base: map[string]*types.Package{},
		aug: map[string]*types.Package{}, exports: map[string]string{},
		limits: map[string]string{},
	}
	envCmd := exec.CommandContext(ctx, goBin, "env", "GOVERSION", "GOOS", "GOARCH")
	envCmd.Dir, envCmd.Env = root, goEnv()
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
		if target[path] {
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
		Types: map[ast.Expr]types.TypeAndValue{}, Defs: map[*ast.Ident]types.Object{},
		Uses: map[*ast.Ident]types.Object{}, Selections: map[*ast.SelectorExpr]*types.Selection{},
		Implicits: map[ast.Node]types.Object{}, Instances: map[*ast.Ident]types.Instance{},
	}
	conf := types.Config{
		Importer: imp, IgnoreFuncBodies: declsOnly, FakeImportC: true,
		Error: func(error) { u.errs++ },
		Sizes: types.SizesFor("gc", p.goarch),
	}
	if lp.Module != nil && lp.Module.GoVersion != "" {
		conf.GoVersion = "go" + lp.Module.GoVersion
	}
	u.pkg, _ = conf.Check(path, p.fset, u.files, u.info)
	return u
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
