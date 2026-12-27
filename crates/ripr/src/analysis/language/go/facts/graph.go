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
}

type graph struct {
	p       *program
	fns     map[string]*fn
	byName  map[string][]*fn // methods by bare name
	vars    map[string]*fn   // package-level variables, as nodes
	extMeth map[string]bool  // method names external code can call
	anyMeth bool             // methods can be called by a name made at run time
	inits   map[string][]string
	// funcMeth maps a method name to the signatures of function types that have it.
	funcMeth map[string]map[string]bool
	reachC   map[string]map[string]bool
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
		}, inits: map[string][]string{}, funcMeth: map[string]map[string]bool{}, reachC: map[string]map[string]bool{}}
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
				case "reflect":
					g.anyMeth = g.anyMeth || f.Name() == "Method" || f.Name() == "MethodByName"
				}
			}
		}
	}
	for _, u := range p.units {
		for _, f := range u.files {
			test := u.isTest[f] || strings.HasSuffix(p.fset.Position(f.Pos()).Filename, "_test.go")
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
					g.collect(n, d)
					g.fns[n.id] = n
					if d.Recv != nil {
						g.byName[d.Name.Name] = append(g.byName[d.Name.Name], n)
					}
				case *ast.GenDecl:
					if d.Tok != token.VAR {
						continue
					}
					for _, s := range d.Specs {
						vs := s.(*ast.ValueSpec)
						for _, name := range vs.Names {
							v, _ := u.info.Defs[name].(*types.Var)
							n := &fn{u: u, file: f, test: test}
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
	return g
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
	if r := g.reachC[start]; r != nil {
		return r
	}
	seen := map[string]bool{}
	dyn := map[string]bool{}
	pkgs := map[string]bool{}
	var work []string
	push := func(id string) {
		if id != "" && !seen[id] {
			seen[id] = true
			work = append(work, id)
		}
	}
	push(start)
	for len(work) > 0 {
		id := work[len(work)-1]
		work = work[:len(work)-1]
		if i := strings.Index(id, "::type "); i > 0 {
			// Methods of a mentioned type that outside code can call by name,
			// and methods for interface calls already seen.
			tn := id[i+len("::type "):]
			for name := range g.extMeth {
				if m := g.fns[id[:i]+"::"+tn+"."+name]; m != nil {
					push(m.id)
				}
			}
			if g.anyMeth {
				for _, m := range g.fns {
					if strings.HasPrefix(m.id, id[:i]+"::"+tn+".") && m.decl.Name.IsExported() {
						push(m.id)
					}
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
	g.reachC[start] = seen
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
