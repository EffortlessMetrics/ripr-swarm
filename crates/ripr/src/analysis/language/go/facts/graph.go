package main

// A reference graph over every loaded function. An edge means "running A may
// run B": any mention of a function counts, and a call through an interface
// reaches every method with that name on a type that could implement it. The
// graph over-approximates on purpose, so "no test reaches it" is only claimed
// when no such chain exists.

import (
	"go/ast"
	"go/token"
	"go/types"
	"maps"
	"path/filepath"
	"slices"
	"strings"
)

type fn struct {
	id    string
	decl  *ast.FuncDecl
	obj   *types.Func
	u     *unit
	file  *ast.File
	test  bool // declared in a _test.go file
	refs  map[string]bool
	dyn   map[string]bool // method names called through an interface
	fails bool            // calls a testing failure method directly
	spec  *ast.ValueSpec  // for a variable
}

type graph struct {
	p       *program
	fns     map[string]*fn
	byName  map[string][]*fn // methods by bare name
	methods map[string][]*fn // methods by package path and receiver type
	vars    map[string]*fn   // package-level variables, as nodes
	extMeth map[string]bool  // method names external code can call
	anyMeth bool             // methods can be called by a name made at run time
	inits   map[string][]string
	// funcMeth maps a method name to the signatures of function types that have it.
	funcMeth map[string]map[string]bool
	reachC   map[string]map[string]bool
	startC   map[string]map[string]bool // what starting the test program of a package runs
	parts    map[string]map[string]bool // what the declaration of a type mentions
	mainOf   map[string]string          // TestMain by package path without `_test`
	linkC    map[string][]string
	linkname bool              // two functions may be one by a //go:linkname comment
	unseen   map[string]string // what files left out of the build may run, and why they are
	setC     map[string][]string
	useC     map[token.Position][]token.Position
	runC     map[string][]*ast.ValueSpec
}

// uses lists by place of declaration where a package-level name is used.
func (g *graph) uses() map[token.Position][]token.Position {
	if g.useC == nil {
		g.useC = map[token.Position][]token.Position{}
		for _, u := range g.p.units {
			for id, o := range u.info.Uses {
				if o.Pkg() != nil && o.Parent() == o.Pkg().Scope() {
					def := g.p.fset.Position(o.Pos())
					g.useC[def] = append(g.useC[def], g.p.fset.Position(id.Pos()))
				}
			}
		}
	}
	return g.useC
}

// runners lists the package variables declared in a directory whose
// initialisers call functions that may do more than give a value.
func (g *graph) runners(dir string) []*ast.ValueSpec {
	if g.runC == nil {
		g.runC = map[string][]*ast.ValueSpec{}
		for _, v := range g.vars {
			if d := filepath.Dir(g.p.fset.Position(v.file.Package).Filename); !v.test && runsCode(v.u.info, v.spec.Values...) && !slices.Contains(g.runC[d], v.spec) {
				g.runC[d] = append(g.runC[d], v.spec)
			}
		}
	}
	return g.runC[dir]
}

// funcID names a function by package path and receiver, independent of which
// type-checked view of the package the object came from.
func funcID(f *types.Func) string {
	if f == nil || f.Pkg() == nil {
		return ""
	}
	f = f.Origin()
	name := f.Name()
	if sig, ok := f.Type().(*types.Signature); ok && sig.Recv() != nil {
		name = recvName(sig.Recv().Type()) + "." + name
	}
	return f.Pkg().Path() + "::" + name
}

func recvName(t types.Type) string {
	if p, ok := t.(*types.Pointer); ok {
		t = p.Elem()
	}
	switch n := types.Unalias(t).(type) {
	case *types.Named:
		return n.Obj().Name()
	}
	return "?"
}

func varID(v *types.Var) string {
	if v == nil || v.Pkg() == nil || v.Parent() != v.Pkg().Scope() {
		return ""
	}
	return v.Pkg().Path() + "::var " + v.Name()
}

func buildGraph(p *program) *graph {
	g := &graph{p: p, fns: map[string]*fn{}, byName: map[string][]*fn{}, vars: map[string]*fn{},
		extMeth: map[string]bool{
			"Error": true, "String": true,
			// The standard library also looks for these without a named interface.
			"Unwrap": true, "Is": true, "As": true, "Timeout": true, "Temporary": true, "IsBoolFlag": true,
			"IsZero": true, "FlushError": true, "EnableFullDuplex": true, "Equal": true, "Compose": true, "Decompose": true,
		}, inits: map[string][]string{}, funcMeth: map[string]map[string]bool{}, reachC: map[string]map[string]bool{}, startC: map[string]map[string]bool{},
		parts: map[string]map[string]bool{}, mainOf: map[string]string{}, linkC: map[string][]string{}}
	seenPkg := map[*types.Package]bool{}
	var scan func(*types.Package)
	scan = func(pkg *types.Package) {
		if pkg == nil || seenPkg[pkg] {
			return
		}
		seenPkg[pkg] = true
		for _, n := range pkg.Scope().Names() {
			tn, ok := pkg.Scope().Lookup(n).(*types.TypeName)
			if !ok {
				continue
			}
			named, ok := types.Unalias(tn.Type()).(*types.Named)
			if !ok {
				continue
			}
			if sig, ok := named.Underlying().(*types.Signature); ok {
				for i := 0; i < named.NumMethods(); i++ {
					m := named.Method(i).Name()
					if g.funcMeth[m] == nil {
						g.funcMeth[m] = map[string]bool{}
					}
					g.funcMeth[m][sigKey(sig)] = true
				}
			}
		}
		if p.list[strings.TrimSuffix(pkg.Path(), "_test")] == nil {
			for _, n := range pkg.Scope().Names() {
				tn, ok := pkg.Scope().Lookup(n).(*types.TypeName)
				if !ok {
					continue
				}
				if it, ok := tn.Type().Underlying().(*types.Interface); ok {
					for i := 0; i < it.NumMethods(); i++ {
						if m := it.Method(i); m.Exported() {
							g.extMeth[m.Name()] = true
						}
					}
				}
			}
		}
		for _, d := range pkg.Imports() {
			scan(d)
		}
	}
	for _, u := range p.units {
		scan(u.pkg)
		for _, o := range u.info.Uses {
			if f, ok := o.(*types.Func); ok && f.Pkg() != nil {
				switch f.Pkg().Path() {
				case "text/template", "html/template":
					g.anyMeth = true
				case "net/rpc", "github.com/stretchr/testify/suite":
					g.anyMeth = true // they look methods up by name
				case "reflect":
					g.anyMeth = g.anyMeth || f.Name() == "Method" || f.Name() == "MethodByName"
				}
			}
		}
	}
	for _, u := range p.units {
		for _, f := range u.files {
			test := u.isTest[f] || strings.HasSuffix(p.fset.Position(f.Pos()).Filename, "_test.go")
			for _, cg := range f.Comments {
				for _, c := range cg.List {
					g.linkname = g.linkname || strings.HasPrefix(c.Text, "//go:linkname ")
				}
			}
			for _, d := range f.Decls {
				switch d := d.(type) {
				case *ast.FuncDecl:
					obj, _ := u.info.Defs[d.Name].(*types.Func)
					if obj == nil {
						continue
					}
					n := &fn{id: funcID(obj), decl: d, obj: obj, u: u, file: f, test: test}
					if d.Name.Name == "init" && d.Recv == nil {
						n.id += "@" + p.fset.Position(d.Pos()).String()
						g.inits[obj.Pkg().Path()] = append(g.inits[obj.Pkg().Path()], n.id)
					}
					if d.Name.Name == "TestMain" && d.Recv == nil && test {
						g.mainOf[strings.TrimSuffix(u.path, "_test")] = n.id
					}
					g.collect(n, d)
					g.fns[n.id] = n
					if d.Recv != nil {
						g.byName[d.Name.Name] = append(g.byName[d.Name.Name], n)
					}
				case *ast.GenDecl:
					for _, s := range d.Specs {
						if ts, ok := s.(*ast.TypeSpec); ok {
							n := &fn{u: u}
							g.collect(n, ts.Type)
							g.parts[u.pkg.Path()+"::type "+ts.Name.Name] = n.refs
						}
						vs, ok := s.(*ast.ValueSpec)
						if !ok || d.Tok != token.VAR {
							continue
						}
						for _, name := range vs.Names {
							v, _ := u.info.Defs[name].(*types.Var)
							n := &fn{u: u, file: f, test: test, spec: vs}
							if v != nil {
								n.id = varID(v)
							}
							if n.id == "" {
								n.id = u.path + "::var _@" + p.fset.Position(name.Pos()).String()
							}
							g.collect(n, vs)
							g.vars[n.id] = n
							// Initialisers run whenever the package is linked.
							g.inits[u.pkg.Path()] = append(g.inits[u.pkg.Path()], n.id)
						}
					}
				}
			}
		}
	}
	g.methods = map[string][]*fn{}
	for id, n := range g.fns {
		if n.decl.Recv != nil {
			if i := strings.LastIndexByte(id, '.'); i > 0 {
				g.methods[id[:i]] = append(g.methods[id[:i]], n)
			}
		}
	}
	return g
}

// setters lists by package variable the functions that may change it while the
// tests run. A mention counts unless it only reads something that holds no
// reference.
func (g *graph) setters() map[string][]string {
	if g.setC != nil {
		return g.setC
	}
	g.setC = map[string][]string{}
	for _, nodes := range []map[string]*fn{g.fns, g.vars} {
		for id, n := range nodes {
			var body ast.Node = n.spec
			if n.decl != nil {
				if n.decl.Body == nil {
					continue
				}
				body = n.decl.Body
			}
			if n.decl == nil || contains(g.inits[n.u.pkg.Path()], id) || g.mainOf[strings.TrimSuffix(n.u.path, "_test")] == id {
				// It runs before the tests, except for closures it leaves behind.
				ast.Inspect(body, func(x ast.Node) bool {
					if lit, ok := x.(*ast.FuncLit); ok {
						g.sets(n, id, lit.Body)
						return false
					}
					return true
				})
				continue
			}
			g.sets(n, id, body)
		}
	}
	return g.setC
}

func (g *graph) sets(n *fn, id string, body ast.Node) {
	info := n.u.info
	root := func(x ast.Expr) *ast.Ident {
		for {
			switch y := ast.Unparen(x).(type) {
			case *ast.Ident:
				return y
			case *ast.SelectorExpr:
				if info.Selections[y] == nil {
					return y.Sel // of another package
				}
				x = y.X
			case *ast.IndexExpr:
				x = y.X
			case *ast.SliceExpr:
				x = y.X
			case *ast.StarExpr:
				x = y.X
			default:
				return nil
			}
		}
	}
	reads, writes := map[*ast.Ident]bool{}, map[*ast.Ident]bool{}
	// look notes a mention that only reads elements.
	look := func(x ast.Expr) {
		switch t := orNil(info.TypeOf(x)).Underlying().(type) {
		case *types.Slice:
			reads[root(x)] = noRefs(t.Elem())
		case *types.Map:
			reads[root(x)] = noRefs(t.Elem()) && noRefs(t.Key())
		}
	}
	ast.Inspect(body, func(x ast.Node) bool {
		switch x := x.(type) {
		case *ast.AssignStmt:
			for _, l := range x.Lhs {
				writes[root(l)] = true
			}
		case *ast.IncDecStmt:
			writes[root(x.X)] = true
		case *ast.RangeStmt:
			look(x.X)
			for _, l := range []ast.Expr{x.Key, x.Value} {
				if l != nil {
					writes[root(l)] = true
				}
			}
		case *ast.UnaryExpr:
			if x.Op == token.AND {
				writes[root(x.X)] = true
			}
		case *ast.SliceExpr:
			writes[root(x.X)] = true
		case *ast.IndexExpr:
			look(x.X)
		case *ast.CallExpr:
			if f, ok := ast.Unparen(x.Fun).(*ast.Ident); ok && f.Name == "len" && len(x.Args) == 1 {
				look(x.Args[0])
			}
		case *ast.SelectorExpr:
			if s := info.Selections[x]; s != nil && s.Kind() == types.MethodVal {
				_, ptr := s.Obj().Type().(*types.Signature).Recv().Type().(*types.Pointer)
				if _, is := s.Recv().Underlying().(*types.Pointer); ptr && !is {
					writes[root(x.X)] = true // takes its address
				}
			}
		}
		return true
	})
	found := map[string]bool{}
	ast.Inspect(body, func(x ast.Node) bool {
		if i, ok := x.(*ast.Ident); ok {
			v, _ := info.Uses[i].(*types.Var)
			name := varID(v)
			if name != "" && !found[name] && (writes[i] || g.vars[name] != nil && !reads[i] && !noRefs(v.Type())) {
				found[name] = true
				g.setC[name] = append(g.setC[name], id)
			}
		}
		return true
	})
}

// noRefs says whether nothing can be changed through a copy of such a value.
func noRefs(t types.Type) bool {
	switch types.TypeString(t, nil) {
	case "error", "reflect.Type", "*regexp.Regexp":
		return true
	}
	switch u := t.Underlying().(type) {
	case *types.Basic:
		return u.Kind() != types.UnsafePointer
	case *types.Signature:
		return true
	case *types.Array:
		return noRefs(u.Elem())
	case *types.Struct:
		for i := 0; i < u.NumFields(); i++ {
			if !noRefs(u.Field(i).Type()) {
				return false
			}
		}
		return true
	}
	return false
}

// linked lists the packages that the test program of a package holds,
// dependencies first: all of them are initialised before a test runs.
func (g *graph) linked(path string) []string {
	path = strings.TrimSuffix(path, "_test")
	if g.linkC[path] == nil {
		seen := map[string]bool{}
		var visit func(*types.Package)
		visit = func(p *types.Package) {
			if !seen[p.Path()] {
				seen[p.Path()] = true
				for _, d := range p.Imports() {
					visit(d)
				}
				g.linkC[path] = append(g.linkC[path], p.Path())
			}
		}
		for _, u := range g.p.units {
			if strings.TrimSuffix(u.path, "_test") == path {
				visit(u.pkg)
			}
		}
	}
	return g.linkC[path]
}

func isTest(n *fn) bool {
	if n == nil || !n.test || n.decl == nil || n.decl.Recv != nil || n.decl.Name.Name == "TestMain" {
		return false
	}
	name := n.decl.Name.Name
	return testName(name, "Test") || testName(name, "Fuzz") || testName(name, "Example")
}

func (g *graph) node(id string) *fn {
	if f := g.fns[id]; f != nil {
		return f
	}
	return g.vars[id]
}

// collect records what the body of n mentions.
func (g *graph) collect(n *fn, root ast.Node) {
	n.refs, n.dyn = map[string]bool{}, map[string]bool{}
	info := n.u.info
	ast.Inspect(root, func(x ast.Node) bool {
		switch x := x.(type) {
		case *ast.Ident:
			switch o := info.Uses[x].(type) {
			case *types.Func:
				if isFailMethod(o) {
					n.fails = true
				}
				if sig, ok := o.Type().(*types.Signature); ok && sig.Recv() != nil && types.IsInterface(sig.Recv().Type()) {
					n.dyn[o.Name()] = true
				} else if id := funcID(o); id != "" {
					n.refs[id] = true
				}
			case *types.Var:
				if id := varID(o); id != "" {
					n.refs[id] = true
				}
			case *types.TypeName:
				// A value of this type may be handed to code that calls its
				// methods through an interface it knows.
				if o.Pkg() != nil {
					n.refs[o.Pkg().Path()+"::type "+o.Name()] = true
				}
			}
		case *ast.CompositeLit:
			if tv, ok := info.Types[x]; ok {
				if nm := namedOf(tv.Type); nm != nil && nm.Obj().Pkg() != nil {
					n.refs[nm.Obj().Pkg().Path()+"::type "+nm.Obj().Name()] = true
				}
			}
		}
		return true
	})
}

func namedOf(t types.Type) *types.Named {
	if t == nil {
		return nil
	}
	if p, ok := types.Unalias(t).(*types.Pointer); ok {
		t = p.Elem()
	}
	n, _ := types.Unalias(t).(*types.Named)
	return n
}

func isFailMethod(f *types.Func) bool {
	if f == nil || f.Pkg() == nil || f.Pkg().Path() != "testing" {
		return false
	}
	switch f.Name() {
	case "Error", "Errorf", "Fatal", "Fatalf", "Fail", "FailNow":
		return true
	}
	return false
}

// reach returns every function that running start may run.
func (g *graph) reach(start string) map[string]bool {
	r := g.reachC[start]
	if r == nil {
		r = map[string]bool{}
		if n := g.fns[start]; isTest(n) {
			// The whole test program starts up before the test runs. That part
			// is the same for every test of a package.
			path := strings.TrimSuffix(n.u.path, "_test")
			if g.startC[path] == nil {
				starts := []string{g.mainOf[path]}
				for _, p := range g.linked(path) {
					starts = append(starts, g.inits[p]...)
				}
				g.startC[path] = g.reachAll(map[string]bool{}, starts)
			}
			r = maps.Clone(g.startC[path])
		}
		r = g.reachAll(r, []string{start})
		g.reachC[start] = r
	}
	return r
}

// reachedFromLeftOut says why a file that may run owner is not in this build, or
// is empty when there is no such file. The file is not type-checked, so every loaded declaration it could
// mean by one of its identifiers counts.
func (g *graph) reachedFromLeftOut(owner string) string {
	if g.unseen != nil {
		return g.unseen[owner]
	}
	g.unseen = map[string]string{}
	for _, f := range g.p.leftOut {
		sees := map[string]bool{}
		var visit func(string)
		visit = func(path string) {
			if lp := g.p.list[path]; lp != nil && !sees[path] {
				sees[path] = true
				for _, d := range lp.Imports {
					visit(d)
				}
			}
		}
		for _, d := range f.imports {
			visit(d)
		}
		var starts []string
		each := func(id, pkg, name string) {
			if f.names[name] && (f.broken || sees[pkg]) {
				starts = append(starts, id)
			}
		}
		for id, n := range g.fns {
			if !n.test {
				each(id, n.obj.Pkg().Path(), n.decl.Name.Name)
			}
		}
		for id, n := range g.vars {
			each(id, n.u.pkg.Path(), id[strings.LastIndexByte(id, ' ')+1:])
		}
		for pkg := range sees {
			for name := range f.names {
				starts = append(starts, pkg+"::type "+name)
			}
			if f.test {
				starts = append(starts, g.inits[pkg]...)
			}
		}
		for id := range g.reachAll(map[string]bool{}, starts) {
			if g.unseen[id] == "" {
				g.unseen[id] = f.reason
			}
		}
	}
	return g.unseen[owner]
}

// reachAll adds to seen, which holds all that its members run, what starts run.
func (g *graph) reachAll(seen map[string]bool, starts []string) map[string]bool {
	dyn := map[string]bool{}
	pkgs := map[string]bool{}
	var work []string
	push := func(id string) {
		if id != "" && !seen[id] {
			seen[id] = true
			work = append(work, id)
		}
	}
	for _, s := range starts {
		push(s)
	}
	for len(work) > 0 {
		id := work[len(work)-1]
		work = work[:len(work)-1]
		if i := strings.Index(id, "::type "); i > 0 {
			// Methods of a mentioned type that outside code can call by name,
			// and methods for interface calls already seen.
			tn := id[i+len("::type "):]
			for r := range g.parts[id] {
				push(r)
			}
			for _, m := range g.methods[id[:i]+"::"+tn] {
				if name := m.decl.Name; g.extMeth[name.Name] || g.anyMeth && name.IsExported() {
					push(m.id)
				}
			}
			continue
		}
		n := g.node(id)
		if n == nil {
			continue
		}
		if !pkgs[n.u.path] {
			pkgs[n.u.path] = true
			for _, in := range g.inits[n.u.pkg.Path()] {
				push(in)
			}
			for _, d := range n.u.pkg.Imports() {
				for _, in := range g.inits[d.Path()] {
					push(in)
				}
			}
		}
		for r := range n.refs {
			push(r)
		}
		for name := range n.dyn {
			if !dyn[name] {
				dyn[name] = true
				for _, m := range g.byName[name] {
					push(m.id)
				}
			}
		}
	}
	return seen
}

// canFail reports whether running id may report a test failure.
func (g *graph) canFail(id string) bool {
	for r := range g.reach(id) {
		if n := g.fns[r]; n != nil && n.fails {
			return true
		}
	}
	return false
}

// tests lists runnable tests in stable order.
func (g *graph) tests() []*fn {
	var out []*fn
	for _, id := range sortedKeys(g.fns) {
		n := g.fns[id]
		if !n.test || n.decl.Recv != nil || n.decl.Body == nil {
			continue
		}
		name := n.decl.Name.Name
		ps := n.decl.Type.Params
		switch {
		case testName(name, "Test") && ps.NumFields() == 1 && name != "TestMain",
			testName(name, "Fuzz") && ps.NumFields() == 1,
			testName(name, "Example") && ps.NumFields() == 0 && n.decl.Type.Results == nil && hasOutput(n):
			out = append(out, n)
		}
	}
	return out
}

// testNames lists the test functions declared in a directory.
func (g *graph) testNames(dir string) (names []string) {
	for _, id := range sortedKeys(g.fns) {
		n := g.fns[id]
		if n.test && n.decl.Recv == nil && testName(n.decl.Name.Name, "Test") && filepath.Dir(g.p.fset.Position(n.decl.Pos()).Filename) == dir {
			names = append(names, n.decl.Name.Name)
		}
	}
	slices.Sort(names)
	return slices.Compact(names)
}

func testName(name, prefix string) bool {
	if !strings.HasPrefix(name, prefix) {
		return false
	}
	rest := name[len(prefix):]
	return rest == "" || strings.ToLower(rest[:1]) != rest[:1] || rest[0] == '_' || (rest[0] >= '0' && rest[0] <= '9')
}

func hasOutput(n *fn) bool {
	for _, cg := range n.file.Comments {
		if cg.Pos() > n.decl.Body.Pos() && cg.End() < n.decl.Body.End() {
			t := strings.ToLower(strings.TrimSpace(cg.Text()))
			if strings.HasPrefix(t, "output:") || strings.HasPrefix(t, "unordered output:") {
				return true
			}
		}
	}
	return false
}

// ordered says whether it matters when a variable is initialised, because its
// initialiser reads another variable or calls a function of the program.
func (g *graph) ordered(n *fn) bool {
	for r := range n.refs {
		if g.node(r) != nil {
			return true
		}
	}
	return false
}
