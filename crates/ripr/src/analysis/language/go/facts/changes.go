package main

// Changed-behaviour sites. The old and new version of each function are walked
// together; every place they differ becomes one site that can be evaluated both
// ways: a condition, a returned or assigned value, or an inserted statement.

import (
	"bytes"
	"go/ast"
	"go/constant"
	"go/parser"
	"go/printer"
	"go/scanner"
	"go/token"
	"go/types"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
)

type siteKind string

const (
	siteCond    siteKind = "condition"       // a condition reads differently
	siteNewCond siteKind = "added_condition" // a branch that did not exist
	siteValue   siteKind = "value"           // a returned, assigned or passed value reads differently
	siteNewStmt siteKind = "added_statement" // a statement that did not exist
	siteOpaque  siteKind = "unmodelled"      // a change this producer cannot evaluate both ways
	siteBody    siteKind = "body"            // a whole function, only for putting back the old one
)

type site struct {
	kind  siteKind
	owner *fn
	node  ast.Node   // node in the new version
	old   ast.Expr   // paired old expression, when there is one
	olds  []ast.Expr // results of the old return statement, when node is one
	line  int
	end   int
	newFn bool
	same  bool // only the name of a constant changed

	was     *ast.FuncDecl // the function the old expression comes from
	loop    bool          // the condition of a for statement
	rewrote bool          // added, while the change took code out of the function
	beside  bool          // added, while the change altered other code of the function

	imports map[string]string // what package names meant in the old file
	label   string            // the key, field or index of an element of a literal
	group   []*site           // without a node: the sites that are put back together
	as      types.Type        // what the old value, a constant without a type of its own, becomes here
}

// otherNames says whether a name in an old expression now stands for something
// else than it did: a local variable that was renamed may leave its name to a
// package variable, and parameters may have changed places.
func (s *site) otherNames(old ast.Expr) bool {
	bad := false
	was, is := params(s.was), params(s.owner.decl)
	ast.Inspect(old, func(n ast.Node) bool {
		id, ok := n.(*ast.Ident)
		if !ok {
			return true
		}
		o := s.owner.u.info.Uses[id]
		if o == nil || o.Parent() == nil {
			return true
		}
		if p, ok := o.(*types.PkgName); ok && s.imports != nil && s.imports[id.Name] != p.Imported().Path() {
			bad = true
		}
		if s.was == nil {
			return true
		}
		_, isPkg := o.(*types.PkgName)
		local := !isPkg && o.Pkg() != nil && o.Parent() != o.Pkg().Scope()
		wasLocal := id.Obj != nil && s.was.Pos() <= id.Obj.Pos() && id.Obj.Pos() < s.was.End()
		i := slices.Index(was, id.Name)
		bad = bad || local != wasLocal || local && i >= 0 && len(is) == len(was) && is[i] != id.Name
		return true
	})
	return bad
}

func params(d *ast.FuncDecl) (names []string) {
	if d != nil {
		for _, f := range d.Type.Params.List {
			for _, id := range f.Names {
				names = append(names, id.Name)
			}
		}
	}
	return names
}

// otherType says whether the old value cannot stand where the new one does, or
// would give the variable it initialises another type.
func (s *site) otherType() bool {
	x, ok := s.node.(ast.Expr)
	info := s.owner.u.info
	was, is := info.Types[s.old].Type, info.Types[x].Type
	if !ok || was == nil || is == nil {
		return false
	}
	want := s.wanted(x)
	if want == nil {
		return !types.AssignableTo(was, is) && !types.AssignableTo(is, was) || !isTyped(was) && !types.Identical(types.Default(was), types.Default(is))
	}
	if !isTyped(was) {
		s.as = types.Default(was)
		if !types.IsInterface(want) {
			s.as = want
		}
	}
	return !types.AssignableTo(was, want)
}

// wanted is the type that the place of a value asks for, or nil when the value
// brings its own.
func (s *site) wanted(x ast.Expr) types.Type {
	info := s.owner.u.info
	var root ast.Node = s.owner.decl
	if s.owner.spec != nil {
		root = s.owner.spec
	}
	var path, around []ast.Node
	ast.Inspect(root, func(n ast.Node) bool {
		if n == nil {
			path = path[:len(path)-1]
			return true
		}
		if around != nil {
			return false
		}
		if n == ast.Node(x) {
			around = slices.Clone(path)
			return false
		}
		path = append(path, n)
		return true
	})
	up := func(i int) ast.Node {
		if i < len(around) {
			return around[len(around)-1-i]
		}
		return nil
	}
	in := func(xs []ast.Expr) int { return slices.Index(xs, x) }
	switch p := up(0).(type) {
	case *ast.KeyValueExpr:
		if lit, ok := up(1).(*ast.CompositeLit); ok && p.Value == x {
			return elementType(info.TypeOf(lit), p.Key, 0)
		}
	case *ast.CompositeLit:
		return elementType(info.TypeOf(p), nil, in(p.Elts))
	case *ast.CallExpr:
		sig, ok := orNil(info.TypeOf(p.Fun)).Underlying().(*types.Signature)
		if i := in(p.Args); ok && !info.Types[p.Fun].IsBuiltin() && i >= 0 {
			if n := sig.Params().Len(); i < n-1 || i < n && !sig.Variadic() || p.Ellipsis.IsValid() {
				return sig.Params().At(i).Type()
			} else if sl, ok := sig.Params().At(n - 1).Type().Underlying().(*types.Slice); ok {
				return sl.Elem()
			}
		}
	case *ast.ReturnStmt:
		var sig types.Type
		if s.owner.obj != nil {
			sig = s.owner.obj.Type()
		}
		for _, n := range around {
			if f, ok := n.(*ast.FuncLit); ok {
				sig = orNil(info.TypeOf(f))
			}
		}
		if f, ok := orNil(sig).Underlying().(*types.Signature); ok && f.Results().Len() == len(p.Results) {
			return f.Results().At(in(p.Results)).Type()
		}
	case *ast.AssignStmt:
		if i := in(p.Rhs); p.Tok != token.DEFINE && len(p.Lhs) == len(p.Rhs) && i >= 0 {
			if id, ok := p.Lhs[i].(*ast.Ident); !ok || id.Name != "_" {
				return info.TypeOf(p.Lhs[i])
			}
		}
	case *ast.ValueSpec:
		if p.Type != nil {
			return info.TypeOf(p.Type)
		}
	}
	return nil
}

// elementType is the type of an element of a literal, by its key or its place.
func elementType(t types.Type, key ast.Expr, i int) types.Type {
	if p, ok := orNil(t).Underlying().(*types.Pointer); ok {
		t = p.Elem()
	}
	switch u := orNil(t).Underlying().(type) {
	case *types.Struct:
		for j := 0; j < u.NumFields(); j++ {
			if id, ok := key.(*ast.Ident); ok && id.Name == u.Field(j).Name() || key == nil && i == j {
				return u.Field(j).Type()
			}
		}
	case *types.Map:
		return u.Elem()
	case *types.Slice:
		return u.Elem()
	case *types.Array:
		return u.Elem()
	}
	return nil
}

// harmless says whether the old value of a site is the new one written another
// way: the same expression, with every constant of the same value and type.
func (s *site) harmless(fs *token.FileSet, x ast.Expr) bool {
	info := s.owner.u.info
	was, is := info.Types[s.old], info.Types[x]
	if s.as != nil && was.Value != nil && is.Value != nil {
		return was.Value.ExactString() == is.Value.ExactString() && types.Identical(s.as, types.Default(is.Type))
	}
	if was.Value != nil && is.Value != nil {
		return was.Value.ExactString() == is.Value.ExactString() && types.Identical(types.Default(was.Type), types.Default(is.Type))
	}
	return folded(fs, info, x) == folded(token.NewFileSet(), info, s.old)
}

func text(fset *token.FileSet, n ast.Node) string {
	if n == nil {
		return ""
	}
	var b bytes.Buffer
	printer.Fprint(&b, fset, n)
	return b.String()
}

func oneLine(s string) string { return strings.Join(strings.Fields(s), " ") }

// anyType is the token form of the type that `any` is another name for.
const anyType = "interface { } "

// tokens writes source as its tokens, without comments, layout and the commas
// and semicolons that only layout asks for.
func tokens(src string) string {
	var b strings.Builder
	var sc scanner.Scanner
	fs := token.NewFileSet()
	sc.Init(fs.AddFile("", fs.Base(), len(src)), []byte(src), func(token.Position, string) {}, 0)
	held := ""
	for {
		_, tok, lit := sc.Scan()
		switch tok {
		case token.EOF:
			return strings.ReplaceAll(b.String(), anyType, "any ")
		case token.COMMA, token.SEMICOLON:
			held = tok.String() + " "
			continue
		case token.RPAREN, token.RBRACK, token.RBRACE:
			held = ""
		}
		b.WriteString(held)
		held = ""
		b.WriteString(spelled(tok, lit) + " ")
	}
}

// spelled writes a token so that text inside a literal is not taken for tokens.
func spelled(tok token.Token, lit string) string {
	if !tok.IsLiteral() {
		return tok.String()
	}
	return strings.ReplaceAll(lit, " ", "\x00")
}

func flat(fs *token.FileSet, n ast.Node) string { return tokens(text(fs, n)) }

type differ struct {
	g     *graph
	old   *token.FileSet
	owner *fn
	out   []*site
	was   *ast.FuncDecl
	from  *account // the file the old version was in
	cut   bool     // some old statement has no counterpart
	acc   *account
	gone  []ast.Stmt      // old statements with no counterpart
	fresh map[string]bool // statements inside inserted code
	deep  int             // inserted branches around the current statement
}

// account records which changed lines of one file the reported changes speak
// for. A line that is neither settled nor covered by a change is reported as
// not evaluated.
type account struct {
	path     string
	dir      string // of the package, in full
	fs, old  *token.FileSet
	file     *ast.File
	oldFile  *ast.File
	was      map[string]part // its declarations
	unparsed bool
	added    map[int]bool
	removed  map[int]bool
	lines    map[int]string // tokens of each new line, and of the old ones
	oldLines map[int]string
	total    int          // lines of the new file
	ok, bad  map[int]bool // new lines, by number
	oldOK    map[int]bool // old lines, by number
	oldBad   map[int]bool
	values   []*site           // changed initialisers of package variables
	whole    map[int]bool      // old lines of functions that are gone altogether
	open     map[int]bool      // new lines with a difference that no change speaks for, whatever else is there
	names    map[string]string // what package names mean in the new file, and in the old one
	oldNames map[string]string
	loud     map[int]bool // lines of imports that change what the program does
	oldLoud  map[int]bool
}

func span(fs *token.FileSet, set map[int]bool, from, to token.Pos) {
	for l := fs.Position(from).Line; l <= fs.Position(to).Line; l++ {
		set[l] = true
	}
}

func (a *account) settle(o, n ast.Node) {
	if o != nil {
		span(a.old, a.oldOK, o.Pos(), o.End())
	}
	if n != nil {
		span(a.fs, a.ok, n.Pos(), n.End())
	}
}

func newAccount(f changedFile, fs *token.FileSet, file *ast.File, src []byte) *account {
	oldSrc := previous(src, f)
	a := &account{path: f.Path, dir: filepath.Dir(fs.Position(file.Package).Filename), fs: fs, old: token.NewFileSet(), file: file, added: map[int]bool{}, removed: map[int]bool{},
		lines: lineTokens(src), oldLines: lineTokens(oldSrc), total: max(1, bytes.Count(src, []byte("\n"))),
		ok: map[int]bool{}, bad: map[int]bool{}, oldOK: map[int]bool{}, oldBad: map[int]bool{}, whole: map[int]bool{}, open: map[int]bool{}, loud: map[int]bool{}, oldLoud: map[int]bool{}}
	if len(oldSrc) > 0 {
		var err error
		a.oldFile, err = parser.ParseFile(a.old, "old.go", oldSrc, parser.ParseComments)
		a.unparsed = err != nil
	}
	a.was = declsOf(a.old, a.oldFile)
	for _, l := range f.Added {
		a.added[l] = true
	}
	for _, r := range f.Removed {
		a.removed[r.Line] = true
	}
	return a
}

// directive reports whether a comment changes what the program is.
func directive(c string) bool {
	for _, p := range []string{"//go:build ", "// +build ", "//go:embed ", "//go:linkname ", "//go:debug ", "//go:wasmimport ", "//go:wasmexport ", "//export "} {
		if strings.HasPrefix(c, p) {
			return true
		}
	}
	return false
}

// lineTokens gives the tokens on each line. Lines that hold only comments,
// brackets or an opening keyword say nothing and are left out.
func lineTokens(src []byte) map[int]string {
	out, says := map[int]string{}, map[int]bool{}
	var sc scanner.Scanner
	fs := token.NewFileSet()
	file := fs.AddFile("", fs.Base(), len(src))
	sc.Init(file, src, func(token.Position, string) {}, scanner.ScanComments)
	for {
		pos, tok, lit := sc.Scan()
		if tok == token.EOF {
			break
		}
		at := fs.PositionFor(pos, false)
		l := at.Line
		switch tok {
		case token.COMMENT:
			if at.Column == 1 && directive(lit) {
				out[l], says[l] = strings.TrimSpace(lit), true
			}
		case token.SEMICOLON, token.COMMA:
		case token.LPAREN, token.RPAREN, token.LBRACE, token.RBRACE, token.LBRACK, token.RBRACK, token.ELSE, token.CONST, token.VAR, token.TYPE:
			out[l] += tok.String() + " "
		default:
			for i, part := range strings.Split(spelled(tok, lit), "\n") {
				out[l+i] += part + " "
				says[l+i] = says[l+i] || part != ""
			}
		}
	}
	for l := range out {
		out[l] = strings.ReplaceAll(out[l], anyType, "any ")
		if !says[l] {
			delete(out, l)
		}
	}
	return out
}

// part is one package-level declaration: a function, or one name or list of
// names of a type, const or var declaration.
type part struct {
	node ast.Node
	tok  token.Token
	text string
}

// declsOf indexes the declarations of a file. A constant that takes its value
// from its place in the list carries that place in its text.
func declsOf(fs *token.FileSet, f *ast.File) map[string]part {
	out := map[string]part{}
	put := func(key string, p part) {
		for i := 2; out[key].node != nil; i++ {
			key = strings.SplitN(key, "#", 2)[0] + "#" + strconv.Itoa(i)
		}
		out[key] = p
	}
	if f == nil {
		return out
	}
	for _, d := range f.Decls {
		switch d := d.(type) {
		case *ast.FuncDecl:
			put("func "+declKey(d), part{d, token.FUNC, flat(fs, d)})
		case *ast.GenDecl:
			above := ""
			for i, s := range d.Specs {
				switch s := s.(type) {
				case *ast.TypeSpec:
					put("type "+s.Name.Name, part{s, token.TYPE, flat(fs, s)})
				case *ast.ValueSpec:
					var names []string
					for _, n := range s.Names {
						names = append(names, n.Name)
					}
					if len(names) > 1 && len(names) == len(s.Values) && (d.Tok == token.VAR || !repeats(d)) {
						for i, n := range s.Names {
							one := &ast.ValueSpec{Names: []*ast.Ident{n}, Type: s.Type, Values: s.Values[i : i+1]}
							key := d.Tok.String() + " " + n.Name
							if n.Name == "_" {
								key += " " + flat(fs, one)
							}
							put(key, part{one, d.Tok, flat(fs, one)})
						}
						continue
					}
					txt := flat(fs, s)
					if d.Tok == token.CONST {
						if len(s.Values) > 0 {
							above = txt[len(strings.Join(names, " , ")):]
						} else {
							txt += above
						}
						if slices.Contains(strings.Fields(txt), "iota") {
							txt += "#" + strconv.Itoa(i)
						}
					}
					key := d.Tok.String() + " " + strings.Join(names, ",")
					if key == "var _" {
						key += " " + txt
					}
					put(key, part{s, d.Tok, txt})
				}
			}
		}
	}
	return out
}

// repeats says whether a constant of the list takes its value from its place.
func repeats(d *ast.GenDecl) bool {
	return slices.ContainsFunc(d.Specs, func(s ast.Spec) bool {
		vs, ok := s.(*ast.ValueSpec)
		return ok && len(vs.Values) == 0
	}) || slices.Contains(strings.Fields(tokens(text(token.NewFileSet(), d))), "iota")
}

func declKey(d *ast.FuncDecl) string {
	if d.Recv == nil || len(d.Recv.List) == 0 {
		return d.Name.Name
	}
	t := d.Recv.List[0].Type
	for {
		switch x := t.(type) {
		case *ast.StarExpr:
			t = x.X
			continue
		case *ast.IndexExpr:
			t = x.X
			continue
		case *ast.IndexListExpr:
			t = x.X
			continue
		case *ast.ParenExpr:
			t = x.X
			continue
		case *ast.Ident:
			return x.Name + "." + d.Name.Name
		}
		return "?." + d.Name.Name
	}
}

// before finds the previous version of a declaration: in the same file, in
// another changed file of the package, or as a function of another name.
func (a *account) before(g *graph, files []*account, key string, n part) (*account, part) {
	if o := a.was[key]; o.node != nil {
		return a, o
	}
	for _, f := range files {
		if o := f.was[key]; o.node != nil && f.dir == a.dir {
			return f, o
		}
	}
	code := func(fs *token.FileSet, d *ast.FuncDecl) string { return flat(fs, d.Type) + flat(fs, d.Body) }
	if nd, ok := n.node.(*ast.FuncDecl); ok && nd.Body != nil {
		for _, f := range files {
			for _, k := range sortedKeys(f.was) {
				od, ok := f.was[k].node.(*ast.FuncDecl)
				if ok && f.dir == a.dir && od.Body != nil && !g.p.declares(a.dir, k) && code(f.old, od) == code(a.fs, nd) {
					if od.Recv == nil {
						return f, part{od, token.FUNC, n.text}
					}
					return f, f.was[k] // an interface may ask for the name
				}
			}
		}
	}
	return a, part{}
}

// changedSites pairs the declarations of one file with their previous version,
// which any of the changed files may hold.
func changedSites(g *graph, a *account, files []*account) []*site {
	file := g.p.fset.Position(a.file.Package).Filename
	if a.oldFile != nil {
		keepImports(g, file, a.oldFile)
		for _, d := range a.oldFile.Decls {
			if gd, ok := d.(*ast.GenDecl); ok {
				keepConsts(g, file, gd)
			}
		}
	}
	a.imports(g)
	is := declsOf(a.fs, a.file)
	touched := func(fs *token.FileSet, n ast.Node, changed map[int]bool) bool {
		for l := fs.Position(n.Pos()).Line; l <= fs.Position(n.End()).Line; l++ {
			if changed[l] {
				return true
			}
		}
		return false
	}
	fns := map[ast.Node]*fn{}
	for _, n := range g.fns {
		fns[n.decl] = n
	}
	var out []*site
	for _, key := range sortedKeys(is) {
		n := is[key]
		from, o := a.before(g, files, key, n)
		if o.node != nil && o.text == n.text {
			from.settle(o.node, nil)
			a.settle(nil, n.node)
			if from != a && a.elsewhere(g, from, key, n) {
				a.open[a.fs.Position(n.node.Pos()).Line] = true
			}
			continue
		}
		if !touched(a.fs, n.node, a.added) && (o.node == nil || !touched(from.old, o.node, from.removed)) {
			if n.tok == token.CONST && o.node != nil && strings.Contains(o.text+n.text, "#") {
				// Another constant of the list moved it, and its value with it.
				a.open[a.fs.Position(n.node.Pos()).Line] = true
			}
			continue
		}
		if n.tok != token.FUNC {
			open := false
			switch {
			case o.node == nil:
				if a.onlyAdds(g, files, n) {
					a.settle(nil, n.node)
				} else {
					open = true
				}
			case from != a:
				open = true
			case a.sameValues(g, o, n):
				a.settle(o.node, n.node)
			default:
				a.shuffled(o.node, n.node)
				open = !a.initialisers(g, o, n)
			}
			if _, ok := n.node.(*ast.ValueSpec); ok && open {
				a.bad[a.fs.Position(n.node.Pos()).Line] = true // another name on the line may be settled
			}
			continue
		}
		own, nd := fns[n.node], n.node.(*ast.FuncDecl)
		if own == nil || own.test || nd.Body == nil {
			continue
		}
		d := &differ{g: g, old: from.old, owner: own, acc: a, from: from, fresh: map[string]bool{}}
		od, _ := o.node.(*ast.FuncDecl)
		if od == nil || od.Body == nil {
			d.inserted(nd.Body.List, true)
			if len(d.out) > 0 {
				a.settle(nil, nd)
			}
		} else {
			d.was = od
			d.rename(od, nd)
			d.function(od, nd)
		}
		isNew := func(s *site) bool { return s.kind == siteNewStmt || s.kind == siteNewCond }
		altered := slices.ContainsFunc(d.out, func(s *site) bool { return !isNew(s) })
		for _, s := range d.out {
			s.rewrote, s.beside = isNew(s) && d.cut, isNew(s) && altered
			s.imports = from.oldNames
		}
		out = append(out, d.out...)
	}
	for _, key := range sortedKeys(a.was) {
		o := a.was[key]
		if is[key].node != nil {
			continue
		}
		if g.p.declares(a.dir, key) || o.tok == token.TYPE && types.Universe.Lookup(strings.TrimPrefix(key, "type ")) == nil || o.tok == token.CONST {
			// It is in another file, or every line that used it changed too.
			a.settle(o.node, nil)
		} else if o.tok == token.FUNC {
			span(a.old, a.whole, o.node.Pos(), o.node.End())
		}
	}
	a.initOrder(g, is)
	return out
}

// shuffled settles the lines that a changed declaration only moved or
// realigned. The order of anything but interface methods can matter.
func (a *account) shuffled(o, n ast.Node) {
	ts, ok := n.(*ast.TypeSpec)
	if ok {
		_, ok = ts.Type.(*ast.InterfaceType)
	}
	if !ok && !sameOrder(linesOf(a.old, a.oldLines, o), linesOf(a.fs, a.lines, n)) {
		return
	}
	left := map[string][]int{}
	for l := a.old.Position(o.Pos()).Line; l <= a.old.Position(o.End()).Line; l++ {
		if t := a.oldLines[l]; a.removed[l] && t != "" {
			left[t] = append(left[t], l)
		}
	}
	for l := a.fs.Position(n.Pos()).Line; l <= a.fs.Position(n.End()).Line; l++ {
		if ls := left[a.lines[l]]; a.added[l] && len(ls) > 0 {
			a.ok[l], a.oldOK[ls[0]], left[a.lines[l]] = true, true, ls[1:]
		}
	}
}

func linesOf(fs *token.FileSet, lines map[int]string, n ast.Node) (out []string) {
	for l := fs.Position(n.Pos()).Line; l <= fs.Position(n.End()).Line; l++ {
		if lines[l] != "" {
			out = append(out, lines[l])
		}
	}
	return out
}

// sameOrder says whether what two lists share is in the same order in both.
func sameOrder(xs, ys []string) bool {
	common := func(xs, ys []string) (out []string) {
		left := map[string]int{}
		for _, y := range ys {
			left[y]++
		}
		for _, x := range xs {
			if left[x] > 0 {
				left[x]--
				out = append(out, x)
			}
		}
		return out
	}
	return slices.Equal(common(xs, ys), common(ys, xs))
}

// sameValues reports whether constants are only written another way.
func (a *account) sameValues(g *graph, o, n part) bool {
	i := slices.IndexFunc(g.p.units, func(u *unit) bool { return slices.Contains(u.files, a.file) })
	if n.tok != token.CONST || i < 0 || strings.Contains(o.text+n.text, "#") {
		return false
	}
	u := g.p.units[i]
	ov, nv := o.node.(*ast.ValueSpec), n.node.(*ast.ValueSpec)
	if len(ov.Values) != len(nv.Values) || len(nv.Values) != len(nv.Names) || flat(a.old, ov.Type) != flat(a.fs, nv.Type) {
		return false
	}
	for i, x := range nv.Values {
		y := ov.Values[i]
		if types.CheckExpr(a.fs, u.pkg, x.Pos(), y, u.info) != nil {
			return false
		}
		was, is := u.info.Types[y], u.info.Types[x]
		if was.Value == nil || is.Value == nil || !constant.Compare(was.Value, token.EQL, is.Value) || nv.Type == nil && u.info.Defs[nv.Names[i]].Type() != was.Type {
			return false
		}
	}
	return true
}

// initialisers makes a site of each changed value of a package variable. It is
// kept only when a test notices the old value; see run. It says whether the
// sites stand for the whole difference.
func (a *account) initialisers(g *graph, o, n part) bool {
	if n.tok != token.VAR {
		return false
	}
	ov, nv := o.node.(*ast.ValueSpec), n.node.(*ast.ValueSpec)
	if len(nv.Values) != len(nv.Names) || len(ov.Values) != len(nv.Values) || flat(a.old, ov.Type) != flat(a.fs, nv.Type) {
		return false
	}
	var sites []*site
	for i, x := range nv.Values {
		if flat(a.old, ov.Values[i]) == flat(a.fs, x) {
			continue
		}
		var own *fn
		for id, v := range g.vars {
			if strings.HasSuffix(id, "::var "+nv.Names[i].Name) && v.file == a.file {
				own = &fn{id: id, u: v.u, file: v.file, spec: v.spec, decl: &ast.FuncDecl{Name: nv.Names[i],
					Type: &ast.FuncType{Func: nv.Pos(), Params: &ast.FieldList{}}, Body: &ast.BlockStmt{}}}
			}
		}
		lit := false
		ast.Inspect(ov.Values[i], func(x ast.Node) bool {
			_, isLit := x.(*ast.FuncLit)
			lit = lit || isLit
			return true
		})
		if own == nil || lit {
			return false
		}
		var group []*site
		for _, l := range a.elements(a, &site{owner: own, imports: a.oldNames}, ov.Values[i], x) {
			group = append(group, &site{kind: siteValue, owner: own, node: l.new, old: l.old, label: l.label, imports: a.oldNames,
				line: a.fs.Position(l.new.Pos()).Line, end: a.fs.Position(l.new.End()).Line})
		}
		sites = append(sites, group...)
		a.settle(ov.Values[i], x)
	}
	a.values = append(a.values, sites...)
	return true
}

// element is a changed part of a value and its previous version.
type element struct {
	old, new ast.Expr
	label    string // its key, field or index in the literal around it
}

const maxElements = 40

// splitter finds the changed elements of a value.
type splitter struct {
	a, to  *account // of the old and the new version
	u      *unit
	folded bool // the old value type-checks, so constants can be compared by value
	out    []element
	lines  []int // of changes that cannot be put back by themselves
}

// elements splits a changed value into the elements of its composite literals
// that changed, so that a test which looks at one does not speak for another.
// An element that was added, removed or moved has no other version. The whole
// literal stands for it when nothing else in it changed; otherwise its line is
// reported as not evaluated. to is the account of the new version, and s a site
// at n.
func (a *account) elements(to *account, s *site, o, n ast.Expr) []element {
	u := s.owner.u
	sp := &splitter{a: a, to: to, u: u}
	sp.folded = types.CheckExpr(to.fs, u.pkg, n.Pos(), o, u.info) == nil && !s.otherNames(o)
	sp.split(o, n, "")
	if len(sp.out) > maxElements {
		for _, e := range sp.out {
			sp.limit(e.new.Pos())
		}
		sp.out = nil
	}
	for _, l := range sp.lines {
		to.open[l] = true
	}
	return sp.out
}

func (s *splitter) limit(at token.Pos) { s.lines = append(s.lines, s.to.fs.Position(at).Line) }

func (s *splitter) same(o, n ast.Expr) bool {
	return flat(s.a.old, o) == flat(s.to.fs, n) || s.folded && folded(s.a.old, s.u.info, o) == folded(s.to.fs, s.u.info, n)
}

func inLiteral(x ast.Expr) (*ast.CompositeLit, bool) {
	x = ast.Unparen(x)
	if p, ok := x.(*ast.UnaryExpr); ok && p.Op == token.AND {
		x = ast.Unparen(p.X)
	}
	c, ok := x.(*ast.CompositeLit)
	return c, ok
}

func (s *splitter) split(o, n ast.Expr, label string) {
	if s.same(o, n) {
		return
	}
	if oc, ok := ast.Unparen(o).(*ast.CallExpr); ok {
		nc, ok := ast.Unparen(n).(*ast.CallExpr)
		if ok && len(oc.Args) == len(nc.Args) && flat(s.a.old, oc.Fun) == flat(s.to.fs, nc.Fun) && oc.Ellipsis.IsValid() == nc.Ellipsis.IsValid() {
			lits := true // whether only literals changed
			for i := range nc.Args {
				_, was := inLiteral(oc.Args[i])
				_, is := inLiteral(nc.Args[i])
				lits = lits && (was && is || s.same(oc.Args[i], nc.Args[i]))
			}
			for i := 0; lits && i < len(nc.Args); i++ {
				s.split(oc.Args[i], nc.Args[i], label)
			}
			if lits {
				return
			}
		}
	}
	ol, ok1 := inLiteral(o)
	nl, ok2 := inLiteral(n)
	if ok1 && ok2 {
		s.literal(o, n, ol, nl, label)
	} else {
		s.out = append(s.out, element{o, n, label})
	}
}

// literal compares two versions of a composite literal.
func (s *splitter) literal(o, n ast.Expr, ol, nl *ast.CompositeLit, label string) {
	line := s.limit
	whole := func() {
		if ol.Type == nil {
			if nl.Type == nil {
				o = typed(s.u, ol, nl)
			} else {
				o = nil
			}
		}
		if o == nil {
			line(nl.Pos())
			return
		}
		s.out = append(s.out, element{o, n, label})
	}
	if ol.Type != nil && nl.Type != nil && flat(s.a.old, ol.Type) != flat(s.to.fs, nl.Type) {
		if slices.EqualFunc(ol.Elts, nl.Elts, func(x, y ast.Expr) bool { return flat(s.a.old, x) == flat(s.to.fs, y) }) {
			whole()
		} else {
			line(nl.Pos())
		}
		return
	}
	was, ok1 := s.keys(s.a.old, ol, nl)
	is, ok2 := s.keys(s.to.fs, nl, nl)
	if !ok1 || !ok2 || len(ol.Elts) > 0 && len(nl.Elts) > 0 && (was == nil) != (is == nil) {
		line(nl.Pos())
		return
	}
	at := make([]int, len(nl.Elts)) // where each element was, or -1
	used := map[int]bool{}
	for i, x := range nl.Elts {
		at[i] = -1
		for j, y := range ol.Elts {
			if at[i] < 0 && !used[j] && (is != nil && was[j] == is[i] || is == nil && s.same(y, x)) {
				at[i], used[j] = j, true
			}
		}
	}
	gone := len(ol.Elts) - len(used)
	if is == nil && len(ol.Elts) == len(nl.Elts) && !slices.ContainsFunc(at, func(j int) bool { return j >= 0 && at[j] != j }) {
		for i := range at { // the rest stayed where it was
			at[i] = i
		}
		gone = 0
	}
	type pair struct{ old, new ast.Expr }
	var changed []pair
	var added, moved []ast.Expr
	order := is == nil || runsCode(s.u.info, n) || s.dynamic(nl)
	for i, x := range nl.Elts {
		j := at[i]
		if j < 0 {
			added = append(added, x)
			continue
		}
		if !s.same(ol.Elts[j], x) {
			changed = append(changed, pair{ol.Elts[j], x})
		}
		for k, l := range at {
			if order && l >= 0 && (k < i) != (l < j) && k != i {
				moved = append(moved, x)
				break
			}
		}
	}
	if len(changed) == 0 && (len(added)+gone == 1 && len(moved) == 0 || len(added)+gone == 0 && len(moved) > 0) {
		whole()
		return
	}
	for _, x := range append(added, moved...) {
		line(x.Pos())
	}
	if gone > 0 {
		line(nl.Rbrace) // it has no line of its own
	}
	for _, c := range changed {
		name := "[" + strconv.Itoa(slices.Index(nl.Elts, c.new)) + "]"
		if kv, ok := c.new.(*ast.KeyValueExpr); ok {
			name = oneLine(text(s.to.fs, kv.Key))
		} else if is != nil {
			name = is[slices.Index(nl.Elts, c.new)]
		}
		s.split(value(c.old), value(c.new), name)
	}
}

// keys names the elements of a literal by key or field, or is nil when they go
// by their place. It fails when some have a name and others do not, or two have
// the same.
func (s *splitter) keys(fs *token.FileSet, lit, like *ast.CompositeLit) (names []string, ok bool) {
	t := s.u.info.TypeOf(like)
	if p, ok := orNil(t).Underlying().(*types.Pointer); ok {
		t = p.Elem()
	}
	st, _ := orNil(t).Underlying().(*types.Struct)
	seen := map[string]bool{}
	for i, x := range lit.Elts {
		name := ""
		if kv, ok := x.(*ast.KeyValueExpr); ok {
			if name = flat(fs, kv.Key); st == nil && s.folded {
				name = folded(fs, s.u.info, kv.Key)
			}
			name = strings.TrimSpace(name)
		} else if st != nil && i < st.NumFields() {
			name = st.Field(i).Name()
		}
		if name != "" && seen[name] || i > 0 && (name == "") != seen[""] {
			return nil, false
		}
		seen[name] = true
		names = append(names, name)
	}
	if seen[""] {
		return nil, true
	}
	return names, true
}

// dynamic says whether two keys of a map literal may turn out to be one, so
// that the later element wins.
func (s *splitter) dynamic(lit *ast.CompositeLit) bool {
	return isMap(s.u.info.TypeOf(lit)) && slices.ContainsFunc(lit.Elts, func(x ast.Expr) bool {
		kv, ok := x.(*ast.KeyValueExpr)
		return ok && s.u.info.Types[kv.Key].Value == nil
	})
}

func value(x ast.Expr) ast.Expr {
	if kv, ok := x.(*ast.KeyValueExpr); ok {
		return kv.Value
	}
	return x
}

// typed writes the old version of an element whose literal leaves out its type.
func typed(u *unit, o, n *ast.CompositeLit) ast.Expr {
	t := u.info.Types[n].Type
	if t == nil {
		return nil
	}
	p, isPtr := types.Unalias(t).(*types.Pointer)
	if isPtr {
		t = p.Elem()
	}
	x, err := parser.ParseExpr(types.TypeString(t, func(p *types.Package) string {
		if p == u.pkg {
			return ""
		}
		return p.Name()
	}))
	if err != nil {
		return nil
	}
	lit := &ast.CompositeLit{Type: x, Lbrace: o.Lbrace, Elts: o.Elts, Rbrace: o.Rbrace}
	if isPtr {
		return &ast.UnaryExpr{OpPos: o.Lbrace, Op: token.AND, X: lit}
	}
	return lit
}

// onlyAdds says whether a new constant, type or variable changes nothing by
// itself: no line that was there before uses it, and nothing runs for it. The
// lines that do use it are changes of their own.
func (a *account) onlyAdds(g *graph, files []*account, n part) bool {
	var names []*ast.Ident
	switch s := n.node.(type) {
	case *ast.TypeSpec:
		names = []*ast.Ident{s.Name}
	case *ast.ValueSpec:
		names = s.Names
		for _, u := range g.p.units {
			if slices.Contains(u.files, a.file) && runsCode(u.info, s.Values...) {
				return false
			}
		}
	}
	added := map[string]map[int]bool{}
	for _, f := range files {
		added[f.fs.Position(f.file.Package).Filename] = f.added
	}
	return !slices.ContainsFunc(names, func(name *ast.Ident) bool {
		return slices.ContainsFunc(g.uses()[a.fs.Position(name.Pos())], func(at token.Position) bool {
			return !strings.HasSuffix(at.Filename, "_test.go") && !added[at.Filename][at.Line]
		})
	})
}

// stood says whether code that was taken for new has no line the diff added. It
// was there before, beside code that changed around it, so taking it away does
// not give the old version.
func (a *account) stood(s *site) bool {
	if s.kind != siteNewCond && s.kind != siteNewStmt {
		return false
	}
	end := s.end
	if n, ok := s.node.(*ast.CaseClause); ok {
		end = a.fs.Position(n.Colon).Line
	}
	for l := s.line; l <= end; l++ {
		if a.added[l] {
			return false
		}
	}
	return true
}

// elsewhere says whether an unchanged declaration means something else in the
// file it moved to: its package names, or when it is initialised.
func (a *account) elsewhere(g *graph, from *account, key string, n part) bool {
	if key == "func init" || strings.HasPrefix(key, "func init#") {
		return true
	}
	if vs, ok := n.node.(*ast.ValueSpec); ok && n.tok == token.VAR && len(g.runners(a.dir)) > 1 && a.runner(g, vs) {
		return true
	}
	other := false
	ast.Inspect(n.node, func(x ast.Node) bool {
		if s, ok := x.(*ast.SelectorExpr); ok {
			if id, ok := s.X.(*ast.Ident); ok && from.oldNames[id.Name] != "" && a.names[id.Name] != from.oldNames[id.Name] {
				other = true
			}
		}
		return !other
	})
	return other
}

// runner says whether initialising a package variable runs code that may do
// more than give its value.
func (a *account) runner(g *graph, vs *ast.ValueSpec) bool {
	return slices.ContainsFunc(g.runners(a.dir), func(s *ast.ValueSpec) bool { return s.Pos() <= vs.Pos() && vs.Pos() < s.End() })
}

// initOrder notes package variables that changed places while initialising
// them runs code, as each may see what another did.
func (a *account) initOrder(g *graph, is map[string]part) {
	type place struct{ was, line, pos int }
	var vars []place
	for key, n := range is {
		vs, ok := n.node.(*ast.ValueSpec)
		o := a.was[key]
		if ok && n.tok == token.VAR && o.node != nil && a.runner(g, vs) {
			vars = append(vars, place{int(o.node.Pos()), a.fs.Position(vs.Pos()).Line, int(vs.Pos())})
		}
	}
	slices.SortFunc(vars, func(x, y place) int { return x.pos - y.pos })
	at := 0
	for i, v := range vars {
		for j, w := range vars {
			if (i < j) != (v.was < w.was) && i != j && (at == 0 || !a.added[at] && a.added[v.line]) {
				at = v.line
			}
		}
	}
	if at > 0 {
		a.open[at] = true
	}
}

// imports notes what the package names of both versions stand for, and the
// lines of imports that change what the program does without a change where
// they are used.
func (a *account) imports(g *graph) {
	type imported struct {
		spec *ast.ImportSpec
		path string
		name string
	}
	read := func(f *ast.File) (out []imported) {
		if f == nil {
			return nil
		}
		for _, s := range f.Imports {
			path, err := strconv.Unquote(s.Path.Value)
			if err != nil {
				continue
			}
			i := imported{s, path, path[strings.LastIndex(path, "/")+1:]}
			if s.Name != nil {
				i.name = s.Name.Name
			} else if path != "C" {
				if pkg, err := (mapImporter{g.p, nil, ""}).Import(path); err == nil && pkg != nil {
					i.name = pkg.Name()
				}
			}
			out = append(out, i)
		}
		return out
	}
	names := func(list []imported) map[string]string {
		out := map[string]string{}
		for _, i := range list {
			out[i.name] = i.path
		}
		return out
	}
	was, is := read(a.oldFile), read(a.file)
	a.oldNames, a.names = names(was), names(is)
	var info *types.Info
	for _, u := range g.p.units {
		if slices.Contains(u.files, a.file) {
			info = u.info
		}
	}
	// A line that did not change and still names the package.
	kept := func(name string) bool {
		found := false
		ast.Inspect(a.file, func(n ast.Node) bool {
			if s, ok := n.(*ast.SelectorExpr); ok {
				if id, ok := s.X.(*ast.Ident); ok && id.Name == name && !a.added[a.fs.Position(id.Pos()).Line] {
					o := info.Uses[id]
					_, isPkg := o.(*types.PkgName)
					found = found || isPkg || o != nil && o.Pkg() != nil && o.Parent() == o.Pkg().Scope()
				}
			}
			return !found
		})
		return found
	}
	silent := func(i imported, others []imported) bool {
		return i.path == "embed" || slices.ContainsFunc(others, func(o imported) bool { return o.path == i.path })
	}
	for _, i := range is {
		if (i.name == "_" || i.name == "." && a.oldFile != nil) && !silent(i, was) ||
			a.oldNames[i.name] != "" && a.oldNames[i.name] != i.path && i.name != "_" && i.name != "." && kept(i.name) {
			span(a.fs, a.loud, i.spec.Pos(), i.spec.End())
		}
	}
	for _, i := range was {
		if (i.name == "_" || i.name == ".") && !silent(i, is) || a.names[i.name] == "" && kept(i.name) {
			span(a.old, a.oldLoud, i.spec.Pos(), i.spec.End())
		}
	}
	if a.oldFile != nil && a.oldFile.Name.Name != a.file.Name.Name {
		span(a.fs, a.loud, a.file.Package, a.file.Name.End())
	}
}

// uncovered lists the new-file lines of changes that no reported change
// covers, one for each run of neighbouring lines of a declaration.
func (a *account) uncovered(changes []change) []int {
	covered := func(l int, gone bool) bool {
		for _, c := range changes {
			if c.File == a.path && c.Line <= l && l <= c.EndLine && (!gone || c.Verdict == "unknown") {
				return true
			}
		}
		return false
	}
	// Such a change already says that its whole function was not evaluated.
	rewritten := func(unit int) bool {
		return unit >= 0 && slices.ContainsFunc(changes, func(c change) bool {
			return c.rewritten && c.File == a.path && c.OwnerLine == a.fs.Position(a.file.Decls[unit].Pos()).Line
		})
	}
	skip := func(fs *token.FileSet, f *ast.File) map[int]bool {
		out := map[int]bool{}
		if f == nil {
			return out
		}
		span(fs, out, f.Package, f.Name.End())
		for _, d := range f.Decls {
			if gd, ok := d.(*ast.GenDecl); ok && gd.Tok == token.IMPORT {
				span(fs, out, gd.Pos(), gd.End())
			}
		}
		return out
	}
	type event struct{ line, unit int }
	var events []event
	unit := func(l int) int {
		for i, d := range a.file.Decls {
			from := d.Pos()
			if fd, ok := d.(*ast.FuncDecl); ok && fd.Doc != nil {
				from = fd.Doc.Pos()
			} else if gd, ok := d.(*ast.GenDecl); ok && gd.Doc != nil {
				from = gd.Doc.Pos()
			}
			if a.fs.Position(from).Line <= l && l <= a.fs.Position(d.End()).Line {
				return i
			}
		}
		return -1
	}
	// A directive that only moved is on both sides.
	marks := map[string]int{}
	for l := range a.removed {
		if t := a.oldLines[l]; directive(t + " ") {
			marks[t]++
		}
	}
	for l := range a.added {
		if t := a.lines[l]; directive(t+" ") && marks[t] > 0 {
			marks[t]--
			a.ok[l] = true
		}
	}
	for l := range a.open {
		events = append(events, event{l, unit(l)})
	}
	noise := skip(a.fs, a.file)
	for l := range a.added {
		if a.lines[l] == "" || noise[l] && !a.loud[l] || a.open[l] || a.ok[l] && !a.bad[l] || covered(l, false) {
			continue
		}
		events = append(events, event{l, unit(l)})
	}
	if a.oldFile != nil {
		kept := []int{}
		for l := 1; l <= a.total; l++ {
			if !a.added[l] {
				kept = append(kept, l)
			}
		}
		noise = skip(a.old, a.oldFile)
		gone := make([]int, 0, len(a.removed))
		for l := range a.removed {
			gone = append(gone, l)
		}
		slices.Sort(gone)
		for i, l := range gone {
			t := a.oldLines[l]
			if t == "" || noise[l] && !a.oldLoud[l] || a.oldOK[l] && !a.oldBad[l] {
				continue
			}
			if directive(t + " ") {
				if marks[t] == 0 {
					continue
				}
				marks[t]--
			}
			at := 1
			if k := l - 1 - i; k > 0 && k <= len(kept) {
				at = kept[k-1] + 1
			}
			// The lines of a replaced run answer to each other in order.
			for j := i; j > 0 && gone[j-1] == gone[j]-1 && a.added[at] && a.added[at+1]; j-- {
				at++
			}
			for at = min(at, a.total); at < a.total && a.added[at] && a.lines[at] == ""; at++ {
			}
			u := unit(at)
			if a.whole[l] {
				for j, d := range a.oldFile.Decls {
					if a.old.Position(d.Pos()).Line <= l && l <= a.old.Position(d.End()).Line {
						u = -2 - j
					}
				}
			}
			if !covered(at, true) {
				events = append(events, event{at, u})
			}
		}
	}
	slices.SortStableFunc(events, func(x, y event) int {
		if x.line != y.line {
			return x.line - y.line
		}
		return y.unit - x.unit
	})
	var out []int
	for i, e := range events {
		if rewritten(e.unit) || len(out) > 0 && out[len(out)-1] == e.line {
			continue
		}
		if i > 0 && events[i-1].unit == e.unit {
			next := true
			for l := events[i-1].line + 1; l < e.line; l++ {
				next = next && a.lines[l] == ""
			}
			if next {
				continue
			}
		}
		out = append(out, e.line)
	}
	return out
}

// function compares two versions of one function.
func (d *differ) function(o, n *ast.FuncDecl) {
	d.stmts(o.Body.List, n.Body.List)
	head := func(f *ast.FuncDecl) *ast.FuncDecl { return &ast.FuncDecl{Recv: f.Recv, Name: f.Name, Type: f.Type} }
	if d.same(head(o), head(n)) || d.sameSignature(o, n) {
		d.header(o, o.Body, n, n.Body)
	} else {
		d.acc.bad[d.acc.fs.Position(n.Pos()).Line] = true
	}
	for _, s := range d.gone {
		d.lost(s)
	}
}

// rename gives the parameters of the old version the names they have in the new
// one, where that is only another word for the same thing.
func (d *differ) rename(o, n *ast.FuncDecl) {
	names := func(f *ast.FuncDecl) (out []*ast.Ident) {
		for _, l := range []*ast.FieldList{f.Recv, f.Type.Params, f.Type.Results} {
			if l != nil {
				for _, p := range l.List {
					out = append(out, p.Names...)
				}
			}
		}
		return out
	}
	was, is := names(o), names(n)
	if len(was) != len(is) {
		return
	}
	used, keys := map[string]bool{}, map[*ast.Ident]bool{}
	ast.Inspect(o, func(x ast.Node) bool {
		switch x := x.(type) {
		case *ast.Ident:
			used[x.Name] = true
		case *ast.KeyValueExpr:
			if id, ok := x.Key.(*ast.Ident); ok {
				keys[id] = true // it may name a field
			}
		}
		return true
	})
	to := map[*ast.Object]string{}
	for i, id := range was {
		if id.Name == is[i].Name || id.Name == "_" || is[i].Name == "_" || id.Obj == nil {
			continue
		}
		if used[is[i].Name] || d.owner.u.pkg.Scope().Lookup(id.Name) != nil {
			return
		}
		to[id.Obj] = is[i].Name
	}
	ast.Inspect(o, func(x ast.Node) bool {
		if id, ok := x.(*ast.Ident); ok && !keys[id] && to[id.Obj] != "" {
			id.Name = to[id.Obj]
		}
		return true
	})
	for obj, name := range to {
		obj.Name = name // its position is looked up by name
	}
}

// sameSignature says whether two versions take and give the same types under
// the same names, however these are written.
func (d *differ) sameSignature(o, n *ast.FuncDecl) bool {
	if n.Type.TypeParams != nil || o.Type.TypeParams != nil || (o.Recv == nil) != (n.Recv == nil) || o.Name.Name != n.Name.Name {
		return false
	}
	type param struct {
		name string
		typ  ast.Expr
	}
	list := func(l *ast.FieldList) (out []param) {
		if l == nil {
			return nil
		}
		for _, f := range l.List {
			for _, id := range f.Names {
				out = append(out, param{id.Name, f.Type})
			}
			if len(f.Names) == 0 {
				out = append(out, param{"", f.Type})
			}
		}
		return out
	}
	u := d.owner.u
	for i, l := range []*ast.FieldList{o.Recv, o.Type.Params, o.Type.Results} {
		was, is := list(l), list([]*ast.FieldList{n.Recv, n.Type.Params, n.Type.Results}[i])
		if len(was) != len(is) {
			return false
		}
		for i := range is {
			x, y := was[i].typ, is[i].typ
			if was[i].name != is[i].name {
				return false
			}
			if d.same(x, y) {
				continue
			}
			ex, ok1 := x.(*ast.Ellipsis)
			ey, ok2 := y.(*ast.Ellipsis)
			if ok1 != ok2 {
				return false
			}
			if ok1 {
				x, y = ex.Elt, ey.Elt
			}
			s := &site{owner: d.owner, imports: d.from.oldNames}
			if types.CheckExpr(d.acc.fs, u.pkg, n.Pos(), x, u.info) != nil || s.otherNames(x) {
				return false
			}
			a, b := u.info.Types[x].Type, u.info.Types[y].Type
			if a == nil || b == nil || !types.Identical(a, b) {
				return false
			}
		}
	}
	return true
}

// header settles the lines from the start of a statement to its body, once
// everything between them was compared.
func (d *differ) header(o ast.Node, ob *ast.BlockStmt, n ast.Node, nb *ast.BlockStmt) {
	span(d.old, d.from.oldOK, o.Pos(), ob.Lbrace)
	span(d.acc.fs, d.acc.ok, n.Pos(), nb.Lbrace)
}

func (d *differ) settle(o, n ast.Node) {
	d.from.settle(o, nil)
	d.acc.settle(nil, n)
}

// missed marks a place whose difference no site stands for.
func (d *differ) missed(n ast.Node) { d.acc.bad[d.acc.fs.Position(n.Pos()).Line] = true }

// lost accounts for an old statement with no counterpart: parts that appear
// again in inserted code moved, the rest is gone.
func (d *differ) lost(s ast.Stmt) {
	if d.fresh[flat(d.old, s)] {
		d.settle(s, nil)
		return
	}
	mine := map[int]bool{}
	span(d.old, mine, s.Pos(), s.End())
	for _, c := range inner(s) {
		from, to := d.old.Position(c.Pos()).Line, d.old.Position(c.End()).Line
		for l := from; l <= to; l++ {
			if l != d.old.Position(s.Pos()).Line {
				delete(mine, l)
			}
		}
		d.lost(c)
	}
	for l := range mine {
		d.from.oldBad[l] = true
	}
}

// inner lists the statements directly inside a compound statement.
func inner(s ast.Stmt) []ast.Stmt {
	switch s := s.(type) {
	case *ast.BlockStmt:
		return s.List
	case *ast.IfStmt:
		if s.Else != nil {
			return append(slices.Clone(s.Body.List), s.Else)
		}
		return s.Body.List
	case *ast.ForStmt:
		return s.Body.List
	case *ast.RangeStmt:
		return s.Body.List
	case *ast.SwitchStmt:
		return s.Body.List
	case *ast.TypeSwitchStmt:
		return s.Body.List
	case *ast.CaseClause:
		return s.Body
	case *ast.LabeledStmt:
		return []ast.Stmt{s.Stmt}
	}
	return nil
}

// keepImports makes packages that the change stopped importing known again, so
// that old expressions which use them can still be evaluated.
func keepImports(g *graph, file string, old *ast.File) {
	for _, u := range g.p.units {
		for _, f := range u.files {
			if g.p.fset.Position(f.Package).Filename != file {
				continue
			}
			scope := u.pkg.Scope().Innermost(f.Name.End())
			if scope == nil {
				continue
			}
			for _, s := range old.Imports {
				path, err := strconv.Unquote(s.Path.Value)
				if err != nil || path == "C" || path == "unsafe" {
					continue
				}
				pkg, err := (mapImporter{g.p, nil, ""}).Import(path)
				if err != nil || pkg == nil {
					continue
				}
				name := pkg.Name()
				if s.Name != nil {
					name = s.Name.Name
				}
				if name == "." || name == "_" || scope.Lookup(name) != nil || u.pkg.Scope().Lookup(name) != nil {
					continue
				}
				scope.Insert(types.NewPkgName(token.NoPos, u.pkg, name, pkg))
			}
		}
	}
}

// keepConsts makes literal constants that the change removed or renamed known
// again, so that old expressions which use them can still be evaluated.
func keepConsts(g *graph, file string, d *ast.GenDecl) {
	if d.Tok != token.CONST {
		return
	}
	for _, n := range g.fns {
		if g.p.fset.Position(n.decl.Pos()).Filename != file || n.test {
			continue
		}
		pkg := n.u.pkg
		for _, s := range d.Specs {
			vs, ok := s.(*ast.ValueSpec)
			if !ok || vs.Type != nil || len(vs.Names) != len(vs.Values) {
				continue
			}
			for i, name := range vs.Names {
				lit, ok := vs.Values[i].(*ast.BasicLit)
				if !ok || pkg.Scope().Lookup(name.Name) != nil {
					continue
				}
				v := constant.MakeFromLiteral(lit.Value, lit.Kind, 0)
				pkg.Scope().Insert(types.NewConst(token.NoPos, pkg, name.Name, literalType[lit.Kind], v))
			}
		}
		return
	}
}

var literalType = map[token.Token]types.Type{
	token.INT: types.Typ[types.UntypedInt], token.FLOAT: types.Typ[types.UntypedFloat], token.STRING: types.Typ[types.UntypedString],
	token.CHAR: types.Typ[types.UntypedRune], token.IMAG: types.Typ[types.UntypedComplex],
}

// folded writes an expression with its constants replaced by their values and
// types, so that a renamed constant does not look like a change.
func folded(fs *token.FileSet, info *types.Info, x ast.Expr) string {
	if tv, ok := info.Types[x]; ok && tv.Value != nil {
		return tv.Value.ExactString() + " " + types.TypeString(tv.Type, nil)
	}
	switch x := x.(type) {
	case *ast.ParenExpr:
		return folded(fs, info, x.X)
	case *ast.BinaryExpr:
		return "(" + folded(fs, info, x.X) + x.Op.String() + folded(fs, info, x.Y) + ")"
	case *ast.UnaryExpr:
		return x.Op.String() + folded(fs, info, x.X)
	case *ast.CallExpr:
		s := folded(fs, info, x.Fun) + "("
		for _, a := range x.Args {
			s += folded(fs, info, a) + ","
		}
		return s + ")"
	case *ast.CompositeLit:
		s := flat(fs, x.Type) + "{"
		for _, e := range x.Elts {
			s += folded(fs, info, e) + ","
		}
		return s + "}"
	case *ast.KeyValueExpr:
		return folded(fs, info, x.Key) + ":" + folded(fs, info, x.Value)
	}
	return flat(fs, x)
}

func (d *differ) add(k siteKind, n ast.Node, old ast.Expr, newFn bool) {
	p := d.g.p.fset
	s := &site{kind: k, owner: d.owner, node: n, old: old, line: p.Position(n.Pos()).Line, end: p.Position(n.End()).Line, newFn: newFn, was: d.was}
	d.out = append(d.out, s)
}

func (d *differ) same(o, n ast.Node) bool {
	return flat(d.old, o) == flat(d.g.p.fset, n)
}

// stmts aligns two statement lists on their unchanged members and pairs what
// is left between them in order.
func (d *differ) stmts(old, new []ast.Stmt) {
	ot, nt := make([]string, len(old)), make([]string, len(new))
	for i, s := range old {
		ot[i] = flat(d.old, s)
	}
	for i, s := range new {
		nt[i] = flat(d.g.p.fset, s)
	}
	m, k := len(old), len(new)
	lcs := make([][]int, m+1)
	for i := range lcs {
		lcs[i] = make([]int, k+1)
	}
	for i := m - 1; i >= 0; i-- {
		for j := k - 1; j >= 0; j-- {
			if ot[i] == nt[j] {
				lcs[i][j] = lcs[i+1][j+1] + 1
			} else {
				lcs[i][j] = max(lcs[i+1][j], lcs[i][j+1])
			}
		}
	}
	i, j := 0, 0
	var ro, rn []ast.Stmt
	flush := func() { d.pairRun(ro, rn); ro, rn = nil, nil }
	for i < m || j < k {
		switch {
		case i < m && j < k && ot[i] == nt[j]:
			flush()
			d.settle(old[i], new[j])
			i, j = i+1, j+1
		case j < k && (i == m || lcs[i][j+1] >= lcs[i+1][j]):
			rn = append(rn, new[j])
			j++
		default:
			ro = append(ro, old[i])
			i++
		}
	}
	flush()
}

func shape(s ast.Stmt) string {
	switch s := s.(type) {
	case *ast.IfStmt:
		return "if"
	case *ast.ReturnStmt:
		return "return"
	case *ast.AssignStmt:
		if len(s.Lhs) > 0 {
			if id, ok := s.Lhs[0].(*ast.Ident); ok {
				return "assign " + id.Name
			}
		}
		return "assign"
	case *ast.ExprStmt:
		return "expr"
	case *ast.ForStmt:
		return "for"
	case *ast.RangeStmt:
		return "range"
	case *ast.SwitchStmt:
		return "switch"
	case *ast.TypeSwitchStmt:
		return "typeswitch"
	case *ast.BlockStmt:
		return "block"
	case *ast.DeferStmt:
		return "defer"
	}
	return "other"
}

func (d *differ) pairRun(old, new []ast.Stmt) {
	if len(new) == 1 && len(old) > 0 {
		if f, ok := new[0].(*ast.IfStmt); ok && f.Init == nil && d.same(&ast.BlockStmt{List: old}, f.Body) {
			// These statements ran always before.
			d.settle(&ast.BlockStmt{Lbrace: old[0].Pos(), List: old, Rbrace: old[len(old)-1].End() - 1}, f)
			d.add(siteCond, f.Cond, &ast.Ident{NamePos: f.Cond.Pos(), Name: "true"}, false)
			if f.Else != nil {
				d.nested([]ast.Stmt{f.Else}, false)
			}
			return
		}
	}
	i := 0
	var gone, added []ast.Stmt
	for _, n := range new {
		k := -1
		for j := i; j < len(old); j++ {
			if shape(old[j]) == shape(n) && d.similar(old[j], n) {
				k = j
				break
			}
		}
		if k < 0 {
			before := len(d.out)
			d.inserted([]ast.Stmt{n}, false)
			if len(d.out) > before {
				added = append(added, n)
			}
			continue
		}
		gone = append(gone, old[i:k]...)
		i = k + 1
		d.stmt(old[k], n)
	}
	gone = append(gone, old[i:]...)
	d.cut = d.cut || len(gone) > 0
	// The report of an inserted statement also stands for one like it that was
	// there before.
	for _, o := range gone {
		j := slices.IndexFunc(added, func(n ast.Stmt) bool {
			return shape(o) == shape(n) || inner(o) == nil && inner(n) == nil
		})
		if j < 0 {
			d.gone = append(d.gone, o)
			continue
		}
		added = slices.Delete(added, j, j+1)
		d.settle(o, nil)
	}
}

// similar keeps an inserted `if` from being paired with an unrelated one.
func (d *differ) similar(o, n ast.Stmt) bool {
	oi, ok := o.(*ast.IfStmt)
	if !ok {
		return true
	}
	ni := n.(*ast.IfStmt)
	if d.same(oi.Body, ni.Body) || d.same(oi.Cond, ni.Cond) || d.swapped(oi, ni) {
		return true
	}
	oIds, nIds := idents(oi.Cond), idents(ni.Cond)
	hit := 0
	for k := range oIds {
		if nIds[k] {
			hit++
		}
	}
	return hit > 0
}

func idents(n ast.Node) map[string]bool {
	m := map[string]bool{}
	ast.Inspect(n, func(x ast.Node) bool {
		if id, ok := x.(*ast.Ident); ok && id.Name != "nil" && id.Name != "err" {
			m[id.Name] = true
		}
		return true
	})
	return m
}

// clause compares a simple statement in the head of a compound one.
func (d *differ) clause(o, n ast.Stmt, whole ast.Node) {
	switch {
	case o == nil && n == nil:
	case n == nil:
		d.missed(whole)
	case o == nil || shape(o) != shape(n):
		d.add(siteOpaque, n, nil, false)
	case !d.same(o, n):
		d.stmt(o, n)
	}
}

func (d *differ) stmt(o, n ast.Stmt) {
	switch n := n.(type) {
	case *ast.IfStmt:
		o := o.(*ast.IfStmt)
		d.clause(o.Init, n.Init, n)
		if d.swapped(o, n) {
			// The branches changed places, so the old condition is the opposite.
			d.add(siteCond, n.Cond, &ast.UnaryExpr{OpPos: n.Cond.Pos(), Op: token.NOT, X: &ast.ParenExpr{X: o.Cond}}, false)
			d.settle(o, n)
			return
		}
		if !d.same(o.Cond, n.Cond) {
			d.add(siteCond, n.Cond, o.Cond, false)
		}
		d.header(o, o.Body, n, n.Body)
		d.stmts(o.Body.List, n.Body.List)
		switch {
		case n.Else == nil && o.Else != nil:
			d.gone, d.cut = append(d.gone, o.Else), true
		case n.Else == nil:
		case o.Else == nil:
			d.inserted([]ast.Stmt{n.Else}, false)
		default:
			d.stmts(elseList(o.Else), elseList(n.Else))
		}
	case *ast.BlockStmt:
		d.stmts(o.(*ast.BlockStmt).List, n.List)
	case *ast.ReturnStmt:
		o := o.(*ast.ReturnStmt)
		d.settle(o, n)
		if len(o.Results) != len(n.Results) {
			d.add(siteOpaque, n, nil, false)
			if len(o.Results) > 0 && len(n.Results) > 0 {
				s := d.out[len(d.out)-1]
				s.kind, s.olds = siteValue, o.Results
			}
			return
		}
		for i := range n.Results {
			d.expr(o.Results[i], n.Results[i])
		}
	case *ast.AssignStmt:
		o := o.(*ast.AssignStmt)
		d.settle(o, n)
		if len(o.Rhs) != len(n.Rhs) || len(o.Lhs) != len(n.Lhs) || o.Tok != n.Tok {
			d.add(siteOpaque, n, nil, false)
			return
		}
		for i := range n.Lhs {
			if !d.same(o.Lhs[i], n.Lhs[i]) {
				d.add(siteOpaque, n, nil, false)
				return
			}
		}
		for i := range n.Rhs {
			d.expr(o.Rhs[i], n.Rhs[i])
		}
	case *ast.ExprStmt:
		d.settle(o, n)
		d.expr(o.(*ast.ExprStmt).X, n.X)
	case *ast.ForStmt:
		o := o.(*ast.ForStmt)
		if o.Cond != nil && n.Cond != nil && !d.same(o.Cond, n.Cond) {
			d.add(siteCond, n.Cond, o.Cond, false)
			d.out[len(d.out)-1].loop = true
		} else if (o.Cond == nil) != (n.Cond == nil) {
			d.add(siteOpaque, n, nil, false)
		}
		d.clause(o.Init, n.Init, n)
		d.clause(o.Post, n.Post, n)
		d.header(o, o.Body, n, n.Body)
		d.stmts(o.Body.List, n.Body.List)
	case *ast.RangeStmt:
		o := o.(*ast.RangeStmt)
		if o.Tok != n.Tok || !d.same(o.Key, n.Key) || !d.same(o.Value, n.Value) {
			d.missed(n)
		}
		d.header(o, o.Body, n, n.Body)
		if !d.same(o.X, n.X) {
			d.expr(o.X, n.X)
		}
		d.stmts(o.Body.List, n.Body.List)
	case *ast.SwitchStmt:
		o := o.(*ast.SwitchStmt)
		if (o.Tag == nil) != (n.Tag == nil) {
			d.add(siteOpaque, n, nil, false)
			d.settle(o, n)
			return
		}
		d.clause(o.Init, n.Init, n)
		d.header(o, o.Body, n, n.Body)
		if n.Tag != nil && !d.same(o.Tag, n.Tag) {
			d.expr(o.Tag, n.Tag)
		}
		d.clauses(o.Body.List, n.Body.List)
	case *ast.TypeSwitchStmt:
		o := o.(*ast.TypeSwitchStmt)
		d.clause(o.Init, n.Init, n)
		if !d.same(o.Assign, n.Assign) {
			d.missed(n)
		}
		d.header(o, o.Body, n, n.Body)
		d.clauses(o.Body.List, n.Body.List)
	default:
		d.settle(o, n)
		d.add(siteOpaque, n, nil, false)
	}
}

// swapped says whether the two branches changed places.
func (d *differ) swapped(o, n *ast.IfStmt) bool {
	return o.Else != nil && n.Else != nil && !d.same(o.Body, n.Body) &&
		d.same(o.Body, asBlock(n.Else)) && d.same(asBlock(o.Else), n.Body)
}

func asBlock(s ast.Stmt) *ast.BlockStmt {
	if b, ok := s.(*ast.BlockStmt); ok {
		return b
	}
	return &ast.BlockStmt{List: []ast.Stmt{s}}
}

func elseList(s ast.Stmt) []ast.Stmt {
	if b, ok := s.(*ast.BlockStmt); ok {
		return b.List
	}
	return []ast.Stmt{s}
}

func (d *differ) clauses(old, new []ast.Stmt) {
	key := func(fs *token.FileSet, c *ast.CaseClause) string {
		if c.List == nil {
			return "default"
		}
		var b strings.Builder
		for _, e := range c.List {
			b.WriteString(oneLine(text(fs, e)) + ",")
		}
		return b.String()
	}
	prev, left := map[string]*ast.CaseClause{}, map[*ast.CaseClause]bool{}
	for _, s := range old {
		c := s.(*ast.CaseClause)
		prev[key(d.old, c)], left[c] = c, true
	}
	var fresh []*ast.CaseClause
	var kept []*ast.CaseClause // cases in both, in the old and the new order
	var ranks []int
	for _, s := range new {
		c := s.(*ast.CaseClause)
		if o := prev[key(d.g.p.fset, c)]; o != nil {
			kept, ranks = append(kept, c), append(ranks, slices.Index(old, ast.Stmt(o)))
			delete(left, o)
			span(d.old, d.from.oldOK, o.Case, o.Colon)
			span(d.acc.fs, d.acc.ok, c.Case, c.Colon)
			d.stmts(o.Body, c.Body)
			continue
		}
		fresh = append(fresh, c)
		d.add(siteNewCond, c, nil, false)
		d.nested(c.Body, false)
		d.settle(nil, c)
		d.remember(c)
	}
	for _, s := range old {
		o := s.(*ast.CaseClause)
		if !left[o] {
			continue
		}
		replaced := false
		for _, c := range fresh {
			replaced = replaced || o.List != nil && c.List != nil && d.sameCase(o, c)
		}
		if replaced {
			d.settle(o, nil)
		} else {
			d.gone = append(d.gone, o)
		}
	}
	d.cut = d.cut || len(left) > 0
	d.reordered(kept, ranks, old, new)
}

// reordered notes the first case that changed places with another, unless no
// value can select more than one of the cases.
func (d *differ) reordered(cases []*ast.CaseClause, ranks []int, old, new []ast.Stmt) {
	fell := slices.ContainsFunc(slices.Concat(old, new), func(s ast.Stmt) bool {
		b := s.(*ast.CaseClause).Body
		if len(b) == 0 {
			return false
		}
		f, ok := b[len(b)-1].(*ast.BranchStmt)
		return ok && f.Tok == token.FALLTHROUGH
	})
	if !fell { // the default case waits for the others wherever it stands
		if i := slices.IndexFunc(cases, func(c *ast.CaseClause) bool { return c.List == nil }); i >= 0 {
			cases, ranks = slices.Delete(slices.Clone(cases), i, i+1), slices.Delete(slices.Clone(ranks), i, i+1)
		}
	}
	if slices.IsSorted(ranks) || !fell && d.apart(cases) {
		return
	}
	line := func(i int) int { return d.acc.fs.Position(cases[i].Pos()).Line }
	first := -1
	for i := range cases {
		moved := false
		for j := range cases {
			moved = moved || (i < j) != (ranks[i] < ranks[j]) && i != j
		}
		if moved && (first < 0 || !d.acc.added[first] && d.acc.added[line(i)]) {
			first = line(i)
		}
	}
	d.acc.open[first] = true
}

// apart says whether no two of the cases can match the same value: they are
// distinct constants, or distinct types that are not interfaces.
func (d *differ) apart(cases []*ast.CaseClause) bool {
	info, seen := d.owner.u.info, map[string]bool{}
	if sig := d.owner.obj.Type().(*types.Signature); sig.TypeParams().Len()+sig.RecvTypeParams().Len() > 0 {
		return false // two types may turn out to be one
	}
	for _, c := range cases {
		for _, x := range c.List {
			tv := info.Types[x]
			id := ""
			switch {
			case tv.IsNil():
				id = "nil"
			case tv.IsType() && !types.IsInterface(tv.Type):
				id = "type " + types.TypeString(tv.Type, nil)
			case tv.Value != nil && tv.Value.Kind() != constant.Bool:
				id = tv.Value.ExactString() + " " + types.TypeString(types.Default(tv.Type), nil)
			}
			if id == "" || seen[id] {
				return false
			}
			seen[id] = true
		}
	}
	return true
}

// sameCase says whether a new case is an old one with other values.
func (d *differ) sameCase(o, n *ast.CaseClause) bool {
	if len(o.Body) > 0 && d.same(&ast.BlockStmt{List: o.Body}, &ast.BlockStmt{List: n.Body}) {
		return true
	}
	for _, x := range o.List {
		for _, y := range n.List {
			if d.same(x, y) {
				return true
			}
		}
	}
	return false
}

// remember notes the statements of inserted code, to find moved ones.
func (d *differ) remember(n ast.Node) {
	ast.Inspect(n, func(x ast.Node) bool {
		if s, ok := x.(ast.Stmt); ok {
			d.fresh[flat(d.g.p.fset, s)] = true
		}
		return true
	})
}

// expr descends to a closure body when only that changed; otherwise the whole
// value is the site.
func (d *differ) expr(o, n ast.Expr) {
	if d.same(o, n) {
		return
	}
	if of, ok := o.(*ast.FuncLit); ok {
		if nf, ok := n.(*ast.FuncLit); ok {
			if !d.same(of.Type, nf.Type) {
				d.missed(nf)
			}
			d.stmts(of.Body.List, nf.Body.List)
			return
		}
	}
	if oc, ok := o.(*ast.CallExpr); ok {
		if nc, ok := n.(*ast.CallExpr); ok && len(oc.Args) == len(nc.Args) && d.same(oc.Fun, nc.Fun) {
			lit := false
			for i := range nc.Args {
				if _, ok := nc.Args[i].(*ast.FuncLit); ok && !d.same(oc.Args[i], nc.Args[i]) {
					lit = true
				}
			}
			if lit {
				for i := range nc.Args {
					d.expr(oc.Args[i], nc.Args[i])
				}
				return
			}
		}
	}
	var lits []element
	for _, l := range d.from.elements(d.acc, &site{owner: d.owner, was: d.was, imports: d.from.oldNames}, o, n) {
		if _, isFunc := l.new.(*ast.FuncLit); isFunc && l.new != n {
			lits = append(lits, l)
			continue
		}
		d.add(siteValue, l.new, l.old, false)
		d.out[len(d.out)-1].label = l.label
	}
	for _, l := range lits {
		d.expr(l.old, l.new)
	}
}

// inserted records statements with no counterpart in the old version.
func (d *differ) inserted(list []ast.Stmt, newFn bool) {
	for _, s := range list {
		found := len(d.out)
		if !newFn {
			d.remember(s)
		}
		switch s := s.(type) {
		case *ast.IfStmt:
			d.add(siteNewCond, s.Cond, nil, newFn)
			d.nested(s.Body.List, newFn)
			if s.Else != nil {
				d.nested([]ast.Stmt{s.Else}, newFn)
			}
		case *ast.BlockStmt:
			d.inserted(s.List, newFn)
		case *ast.ForStmt:
			d.add(siteNewStmt, s, nil, newFn)
			d.nested(s.Body.List, newFn)
		case *ast.RangeStmt:
			d.add(siteNewStmt, s, nil, newFn)
			d.nested(s.Body.List, newFn)
		case *ast.SwitchStmt:
			for _, c := range s.Body.List {
				cc := c.(*ast.CaseClause)
				d.add(siteNewCond, cc, nil, newFn)
				d.nested(cc.Body, newFn)
			}
		case *ast.TypeSwitchStmt:
			for _, c := range s.Body.List {
				cc := c.(*ast.CaseClause)
				d.add(siteNewCond, cc, nil, newFn)
				d.nested(cc.Body, newFn)
			}
		case *ast.LabeledStmt:
			d.inserted([]ast.Stmt{s.Stmt}, newFn)
		case *ast.DeclStmt, *ast.EmptyStmt, *ast.BranchStmt:
		default:
			d.add(siteNewStmt, s, nil, newFn)
		}
		if len(d.out) > found {
			d.settle(nil, s)
		} else if _, block := s.(*ast.BlockStmt); !block && !newFn && d.deep == 0 {
			d.missed(s)
		}
	}
}

// nested keeps only the conditions inside an inserted branch: its plain
// statements run exactly when the branch does.
func (d *differ) nested(list []ast.Stmt, newFn bool) {
	keep := len(d.out)
	d.deep++
	d.inserted(list, newFn)
	d.deep--
	out := d.out[:keep]
	for _, s := range d.out[keep:] {
		if s.kind == siteNewCond {
			out = append(out, s)
		}
	}
	d.out = out
}
