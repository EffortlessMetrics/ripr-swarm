package main

// Models of standard-library values with state: sync.Once and mutexes,
// sort.Sort, and the request, recorder and header types that net/http tests
// are written with. Everything here follows the documented behaviour; a call
// that is not listed stays opaque.

import (
	"bytes"
	"encoding/json"
	"go/ast"
	"go/constant"
	"go/types"
	"net/http"
	"net/http/httptest"
	"net/textproto"
	"net/url"
	"strconv"
	"strings"
)

// field returns the cell of a named field of a struct value or pointer.
func field(v val, name string) *cell {
	if c, ok := v.ref.(*cell); ok {
		v = c.v
	}
	s, ok := v.ref.(*structV)
	if !ok || v.t == nil {
		return nil
	}
	st, ok := v.t.Underlying().(*types.Struct)
	if !ok {
		return nil
	}
	for i := 0; i < st.NumFields() && i < len(s.f); i++ {
		if st.Field(i).Name() == name {
			return s.f[i]
		}
	}
	return nil
}

func isPtrTo(v *val, pkg, name string) bool {
	if v == nil || v.k != kPtr || v.t == nil {
		return false
	}
	p, ok := v.t.Underlying().(*types.Pointer)
	return ok && isNamed(p.Elem(), pkg, name)
}

func emptyMap(t types.Type) val {
	return val{k: kMap, t: t, ref: &mapV{&cell{val{k: kMap, ref: &mapData{m: map[string][2]val{}}}}}}
}

// newStruct makes a pointer to a zero struct of the type t points to.
func newStruct(t types.Type) (val, bool) {
	p, ok := t.Underlying().(*types.Pointer)
	if !ok {
		return val{}, false
	}
	z := zero(p.Elem())
	if _, ok := z.ref.(*structV); !ok {
		return val{}, false
	}
	return val{k: kPtr, t: t, ref: &cell{z}}, true
}

func strList(xs []string, t types.Type) val {
	s := &sliceV{len: len(xs), cap: len(xs)}
	for _, x := range xs {
		s.a = append(s.a, &cell{strV(x)})
	}
	return val{k: kSlice, t: t, ref: s}
}

func elemOf(t types.Type) types.Type {
	if m, ok := t.Underlying().(*types.Map); ok {
		return m.Elem()
	}
	return nil
}

// multimap models http.Header and url.Values.
func (in *interp) multimap(name string, m val, args []val, canon bool, t types.Type) (val, bool) {
	mv, ok := m.ref.(*mapV)
	var md *mapData
	if ok {
		md, ok = mv.c.v.ref.(*mapData)
	}
	if m.k == kNil {
		md, ok = &mapData{m: map[string][2]val{}}, true
	}
	if !ok || len(args) == 0 {
		return val{}, false
	}
	k, isStr := args[0].asStr()
	if !isStr {
		return val{}, false
	}
	if canon {
		k = textproto.CanonicalMIMEHeaderKey(k)
	}
	kv := strV(k).withT(args[0].taint)
	id, _ := keyOf(kv)
	ent, has := md.m[id]
	list, isList := ent[1].ref.(*sliceV)
	if has && !isList && ent[1].k != kNil {
		return val{}, false
	}
	taint := m.taint || args[0].taint || ent[1].taint
	if mv != nil {
		taint = taint || mv.c.v.taint
	}
	switch name {
	case "Get":
		if !isList || list.len == 0 {
			return strV("").withT(taint), true
		}
		return list.a[list.off].v.withT(taint), true
	case "Has":
		return boolV(has).withT(taint), true
	case "Values":
		if !has {
			return val{k: kNil, t: t, taint: taint}, true
		}
		return ent[1].withT(taint), true
	case "Set", "Add":
		if mv == nil {
			panic(unwind{cPanic})
		}
		n := &sliceV{}
		if name == "Add" && isList {
			for i := 0; i < list.len; i++ {
				n.a = append(n.a, &cell{list.a[list.off+i].v})
			}
		}
		n.a = append(n.a, &cell{args[1]})
		n.len, n.cap = len(n.a), len(n.a)
		in.mapSet(mv, kv, val{k: kSlice, t: elemOf(m.t), ref: n}, m.t)
		return in.none(), true
	case "Del":
		if mv == nil || !has {
			return in.none(), true
		}
		out := &mapData{m: map[string][2]val{}}
		for _, a := range md.keys {
			if a != id {
				out.keys = append(out.keys, a)
				out.m[a] = md.m[a]
			}
		}
		in.set(mv.c, val{k: kMap, ref: out, taint: mv.c.v.taint || args[0].taint})
		return in.none(), true
	}
	return val{}, false
}

// realRequest makes the request itself, to copy what the library decides.
func realRequest(method, raw string, server bool) (r *http.Request, ok bool) {
	defer func() {
		if recover() != nil {
			ok = false
		}
	}()
	if server {
		return httptest.NewRequest(method, raw, nil), true
	}
	r, err := http.NewRequest(method, raw, nil)
	return r, err == nil
}

func (in *interp) urlValue(u *url.URL, t types.Type) (val, bool) {
	if u.User != nil {
		return val{}, false
	}
	p, ok := newStruct(t)
	if !ok {
		return val{}, false
	}
	for name, s := range map[string]string{"Scheme": u.Scheme, "Opaque": u.Opaque, "Host": u.Host, "Path": u.Path,
		"RawPath": u.RawPath, "RawQuery": u.RawQuery, "Fragment": u.Fragment, "RawFragment": u.RawFragment} {
		if c := field(p, name); c != nil {
			c.v = strV(s)
		}
	}
	for name, b := range map[string]bool{"ForceQuery": u.ForceQuery, "OmitHost": u.OmitHost} {
		if c := field(p, name); c != nil {
			c.v = boolV(b)
		}
	}
	return p, true
}

// request builds what http.NewRequest and httptest.NewRequest return.
func (in *interp) request(name string, args []val, t types.Type) (val, bool) {
	rt := t
	if tup, ok := t.(*types.Tuple); ok {
		rt = tup.At(0).Type()
	}
	var ctx val
	if strings.HasSuffix(name, "WithContext") {
		ctx = args[0]
		args = args[1:]
	}
	m, ok1 := args[0].asStr()
	raw, ok2 := args[1].asStr()
	r, ok3 := newStruct(rt)
	if !ok1 || !ok2 || !ok3 {
		return val{}, false
	}
	if m == "" {
		m = "GET"
	}
	fu, fh, fm := field(r, "URL"), field(r, "Header"), field(r, "Method")
	if fu == nil || fh == nil || fm == nil {
		return val{}, false
	}
	real, ok := realRequest(m, raw, strings.Contains(name, "httptest"))
	if !ok {
		return val{}, false
	}
	u, ok := in.urlValue(real.URL, fieldType(rt, "URL"))
	if !ok {
		return val{}, false
	}
	taint := args[0].taint || args[1].taint
	fu.v, fm.v = u.withT(taint), strV(m).withT(taint)
	fh.v = emptyMap(fieldType(rt, "Header"))
	if c := field(r, "Host"); c != nil {
		c.v = strV(real.Host).withT(taint)
	}
	st := rt.Underlying().(*types.Pointer).Elem().Underlying().(*types.Struct)
	for i := 0; i < st.NumFields(); i++ {
		switch f := st.Field(i); f.Name() {
		case "URL", "Header", "Method", "Host":
		case "RemoteAddr", "RequestURI":
			if strings.Contains(name, "httptest") {
				v := strV("192.0.2.1:1234")
				if f.Name() == "RequestURI" {
					v = strV(real.RequestURI).withT(taint)
				}
				field(r, f.Name()).v = v
			}
		case "ctx":
			field(r, "ctx").v = val{k: kNil, t: f.Type()}
			if strings.HasSuffix(name, "WithContext") {
				field(r, "ctx").v = ctx
			}
		case "TLS":
			if real.TLS != nil {
				field(r, "TLS").v = val{k: kUnknown, t: f.Type(), nn: true, taint: taint}
			}
		case "Form", "PostForm", "MultipartForm", "Response", "TransferEncoding", "Trailer":
		case "Body":
			if args[2].k == kNil && !strings.Contains(name, "httptest") {
				continue
			}
			field(r, f.Name()).v = val{k: kUnknown, t: f.Type(), nn: true, taint: deepTaint(args[2])}
		default:
			field(r, f.Name()).v = unknown(f.Type())
		}
	}
	if _, ok := t.(*types.Tuple); ok {
		return tuple([]val{r, {k: kNil}}), true
	}
	return r, true
}

func fieldType(ptr types.Type, name string) types.Type {
	p, ok := ptr.Underlying().(*types.Pointer)
	if !ok {
		return nil
	}
	st, ok := p.Elem().Underlying().(*types.Struct)
	if !ok {
		return nil
	}
	for i := 0; i < st.NumFields(); i++ {
		if st.Field(i).Name() == name {
			return st.Field(i).Type()
		}
	}
	return nil
}

// recorder models *httptest.ResponseRecorder, which is what a handler's
// ResponseWriter usually is in a test.
func (in *interp) recorder(name string, r val, args []val, t types.Type) (val, bool) {
	code, hdr, body, wrote := field(r, "Code"), field(r, "HeaderMap"), field(r, "Body"), field(r, "wroteHeader")
	if code == nil || hdr == nil || body == nil || wrote == nil {
		return val{}, false
	}
	w, known := wrote.v.asBool()
	if !known && name != "Header" {
		return val{}, false
	}
	switch name {
	case "Header":
		if hdr.v.k == kNil {
			in.set(hdr, emptyMap(hdr.v.t))
		}
		return hdr.v, true
	case "WriteHeader":
		if !w {
			n, ok := args[0].asInt()
			if ok && (n < 100 || n > 999) {
				panic(unwind{cPanic})
			}
			in.set(code, args[0])
			in.set(wrote, boolV(true))
		}
		return in.none(), true
	case "Write", "WriteString":
		txt := args[0]
		if name == "Write" {
			txt = in.conversion(txt, types.Typ[types.String])
		}
		if !w {
			// The first write settles the content type from the text.
			if hdr.v.k == kNil {
				in.set(hdr, emptyMap(hdr.v.t))
			}
			te, ok1 := in.multimap("Get", hdr.v, []val{strV("Transfer-Encoding")}, true, nil)
			has, ok2 := in.multimap("Has", hdr.v, []val{strV("Content-Type")}, true, nil)
			enc, ok3 := te.asStr()
			set, ok4 := has.asBool()
			if !ok1 || !ok2 || !ok3 || !ok4 {
				return val{}, false
			}
			if !set && enc == "" {
				ct := unknown(types.Typ[types.String])
				if s, ok := txt.asStr(); ok {
					ct = strV(http.DetectContentType([]byte(s)))
				}
				in.multimap("Set", hdr.v, []val{strV("Content-Type"), ct.withT(txt.taint || has.taint || te.taint)}, true, nil)
			}
			in.set(code, intV(200))
			in.set(wrote, boolV(true))
		}
		if !in.write(body.v, txt) {
			return val{}, false
		}
		return in.opaque(nil, false, t, false), true
	case "Flush":
		if !w {
			in.set(code, intV(200))
			in.set(wrote, boolV(true))
		}
		if c := field(r, "Flushed"); c != nil {
			in.set(c, boolV(true))
		}
		return in.none(), true
	}
	return val{}, false
}

// writeTo sends text to a writer the evaluator models.
func (in *interp) writeTo(w, text val) bool {
	if in.write(w, text) {
		return true
	}
	if _, ok := w.ref.(stdoutV); ok {
		in.set(in.stdout, concat(in.stdout.v, text))
		return true
	}
	if isPtrTo(&w, "net/http/httptest", "ResponseRecorder") {
		_, ok := in.recorder("WriteString", w, []val{text}, types.NewTuple())
		return ok
	}
	if m, r := in.method(w, "Write"); m != nil {
		_, ok := in.callMethod(m, r, []val{in.conversion(text, bytesType)})
		return ok
	}
	return false
}

// send calls a method of a response writer, whoever declares it.
func (in *interp) send(w val, name string, args ...val) (val, bool) {
	if isPtrTo(&w, "net/http/httptest", "ResponseRecorder") {
		return in.recorder(name, w, args, types.NewTuple())
	}
	if m, r := in.method(w, name); m != nil {
		return in.callMethod(m, r, args)
	}
	return val{}, false
}

func (in *interp) httpError(w, msg val, code int, taint bool) (val, bool) {
	h, ok := in.send(w, "Header")
	if !ok || h.k != kMap {
		return val{}, false
	}
	in.multimap("Del", h, []val{strV("Content-Length")}, true, nil)
	in.multimap("Set", h, []val{strV("Content-Type"), strV("text/plain; charset=utf-8")}, true, nil)
	in.multimap("Set", h, []val{strV("X-Content-Type-Options"), strV("nosniff")}, true, nil)
	in.send(w, "WriteHeader", intV(int64(code)).withT(taint))
	in.writeTo(w, concat(msg, strV("\n")))
	return in.none(), true
}

// encV is a json.Encoder.
type encV struct {
	w    val
	html *cell
}

func jsonString(s string, html bool) string {
	var b bytes.Buffer
	e := json.NewEncoder(&b)
	e.SetEscapeHTML(html)
	_ = e.Encode(s)
	return strings.TrimSuffix(b.String(), "\n")
}

func (in *interp) encoder(name string, r *encV, args []val) (val, bool) {
	switch name {
	case "SetEscapeHTML":
		in.set(r.html, args[0])
		return in.none(), true
	case "Encode":
		html, ok := r.html.v.asBool()
		if !ok {
			return val{}, false
		}
		out, ok := in.jsonMarshal(args[0], html)
		if !ok {
			return val{}, false
		}
		rs := out.ref.([]val)
		if rs[1].k == kNil && !in.writeTo(r.w, concat(in.conversion(rs[0], types.Typ[types.String]), strV("\n"))) {
			return val{}, false
		}
		return rs[1], true
	}
	return val{}, false
}

// number finds the first number inside a struct.
func number(v val) *cell {
	for _, c := range parts(v) {
		if _, ok := c.v.asInt(); ok {
			return c
		}
		if d := number(c.v); d != nil {
			return d
		}
	}
	return nil
}

// isGlobal says whether a cell is a package-level variable or a field of one.
func (in *interp) isGlobal(c *cell) bool {
	for _, g := range in.globals {
		if g == c {
			return true
		}
		for _, f := range parts(g.v) {
			if f == c {
				return true
			}
		}
	}
	return false
}

// captures says whether a closure uses variables of the function around it.
func captures(f val) bool {
	fv, ok := f.ref.(*funcV)
	if !ok || fv.lit == nil {
		return ok && fv.recv != nil
	}
	found := false
	ast.Inspect(fv.lit.Body, func(n ast.Node) bool {
		if id, ok := n.(*ast.Ident); ok {
			if v, ok := fv.u.info.Uses[id].(*types.Var); ok && !v.IsField() && v.Pkg() != nil && v.Parent() != v.Pkg().Scope() &&
				(v.Pos() < fv.lit.Pos() || v.Pos() > fv.lit.End()) {
				found = true
			}
		}
		return !found
	})
	return found
}

func (in *interp) stdlib(name string, recv *val, args []val, t types.Type) (val, bool) {
	short := name[strings.LastIndex(name, ".")+1:]
	if recv != nil {
		if e, ok := recv.ref.(*encV); ok {
			return in.encoder(short, e, args)
		}
		switch {
		case recv.t != nil && short == "Sort" && (isNamed(recv.t, "sort", "StringSlice") || isNamed(recv.t, "sort", "IntSlice")):
			return in.sortPlain(*recv)
		case isPtrTo(recv, "net/http/httptest", "ResponseRecorder"):
			return in.recorder(short, *recv, args, t)
		case recv.t != nil && isNamed(recv.t, "net/http", "Header"):
			return in.multimap(short, *recv, args, true, t)
		case recv.t != nil && isNamed(recv.t, "net/url", "Values"):
			return in.multimap(short, *recv, args, false, t)
		case recv.t != nil && isNamed(recv.t, "net/http", "HandlerFunc") && short == "ServeHTTP":
			return in.callFunc(*recv, args...)
		case isPtrTo(recv, "net/url", "URL") && short == "Query":
			q, ok := field(*recv, "RawQuery").v.asStr()
			if !ok {
				return val{}, false
			}
			taint := deepTaint(*recv)
			m := emptyMap(t)
			vs, _ := url.ParseQuery(q)
			for _, k := range sortedKeys(vs) {
				in.mapSet(m.ref.(*mapV), strV(k), strList(vs[k], elemOf(t)).withT(taint), t)
			}
			return m.withT(taint), true
		case isPtrTo(recv, "sync", "Once") && short == "Do":
			// The number inside says whether it is done, so that copying or
			// assigning a sync.Once does what it does in the program.
			done := number(recv.ref.(*cell).v)
			if done == nil {
				return val{}, false
			}
			if n, ok := done.v.asInt(); !ok || n != 0 {
				return in.none(), ok
			}
			if in.maybe > 0 || in.isGlobal(recv.ref.(*cell)) && captures(args[0]) {
				return val{}, false // another test may have been the first to call it
			}
			in.set(done, constV(constant.MakeInt64(1), done.v.t))
			in.callFunc(args[0])
			return in.none(), true
		case isPtrTo(recv, "sync", "Mutex"), isPtrTo(recv, "sync", "RWMutex"):
			switch short {
			case "Lock", "Unlock", "RLock", "RUnlock":
				in.effect(short) // one lock too many would block for ever
				return in.none(), true
			}
		}
		if isPtrTo(recv, "net/http", "Request") {
			return in.requestCall(short, *recv, args)
		}
		if isPtrTo(recv, "sync", "Pool") {
			// A pool may be emptied at any time, so always making a new value
			// is one of the executions the program must handle.
			switch short {
			case "Put":
				return in.none(), true
			case "Get":
				if f := field(*recv, "New"); f != nil && f.v.k == kFunc {
					return in.callFunc(f.v)
				} else if f != nil && f.v.k == kNil {
					return val{k: kNil}, true
				}
			}
		}
		return val{}, false
	}
	switch name {
	case "context.Background", "context.TODO":
		return val{k: kHost, t: t, ref: &ctxV{}}, true
	case "context.WithValue":
		if args[0].k == kHost && (args[1].k == kConst || args[1].k == kStruct || args[1].k == kPtr) {
			return val{k: kHost, t: t, ref: &ctxV{up: args[0], key: args[1], v: args[2]}}, true
		}
	case "net/http.CanonicalHeaderKey":
		if s, ok := args[0].asStr(); ok {
			return strV(textproto.CanonicalMIMEHeaderKey(s)).withT(args[0].taint), true
		}
	case "net/http/httptest.NewRequest", "net/http.NewRequest", "net/http.NewRequestWithContext", "net/http/httptest.NewRequestWithContext":
		return in.request(name, args, t)
	case "net/http/httptest.NewRecorder":
		r, ok := newStruct(t)
		if !ok {
			return val{}, false
		}
		h, c, b := field(r, "HeaderMap"), field(r, "Code"), field(r, "Body")
		if h == nil || c == nil || b == nil {
			return val{}, false
		}
		buf, ok := newStruct(fieldType(t, "Body"))
		if !ok {
			return val{}, false
		}
		h.v, c.v, b.v = emptyMap(fieldType(t, "HeaderMap")), intV(200), buf
		return r, true
	case "net/http.StatusText":
		if n, ok := args[0].asInt(); ok {
			return strV(http.StatusText(n)).withT(args[0].taint), true
		}
	case "net/http.Error":
		code, ok := args[2].asInt()
		if !ok {
			return val{}, false
		}
		return in.httpError(args[0], args[1], code, args[2].taint)
	case "net/http.NotFound":
		return in.httpError(args[0], strV("404 page not found"), http.StatusNotFound, false)
	case "net/http.NotFoundHandler":
		if n := namedOf(orNil(t)); n != nil {
			http := n.Obj().Pkg().Scope()
			fn, ok1 := http.Lookup("NotFound").(*types.Func)
			ht := http.Lookup("HandlerFunc")
			if ok1 && ht != nil {
				return val{k: kFunc, t: ht.Type(), ref: &funcV{fn: fn}}, true
			}
		}
	case "encoding/json.NewEncoder":
		return val{k: kHost, t: t, ref: &encV{w: args[0], html: &cell{boolV(true)}}}, true
	case "encoding/json.Marshal":
		return in.jsonMarshal(args[0], true)
	case "encoding/json.Unmarshal":
		return in.jsonUnmarshal(args[0], args[1])
	case "sort.Sort", "sort.Stable":
		return in.sortSort(args[0], name == "sort.Stable")
	}
	return val{}, false
}

var bytesType = types.NewSlice(types.Typ[types.Byte])

// jsonMarshal handles a value that writes its own JSON or text, and plain
// strings, numbers and booleans.
func (in *interp) jsonMarshal(v val, html bool) (val, bool) {
	fail := func(err val) val {
		return tuple([]val{{k: kNil, t: bytesType}, err})
	}
	done := func(s string, taint bool) val {
		return tuple([]val{in.conversion(strV(s), bytesType).withT(taint), {k: kNil}})
	}
	for _, name := range []string{"MarshalJSON", "MarshalText"} {
		m, r := in.method(v, name)
		if m == nil {
			continue
		}
		out, ok := in.callMethod(m, r, nil)
		rs, isTuple := out.ref.([]val)
		if !ok || !isTuple || len(rs) != 2 {
			return val{}, false
		}
		switch {
		case rs[1].k == kErr:
			return fail(val{k: kErr, t: rs[1].t, taint: rs[1].taint, ref: &errV{msg: unknown(types.Typ[types.String]), wrap: []val{rs[1]}}}), true
		case rs[1].k != kNil:
			return val{}, false
		}
		s, known := in.conversion(rs[0], types.Typ[types.String]).asStr()
		if !known {
			return val{}, false
		}
		if name == "MarshalText" {
			s = jsonString(s, html)
		}
		var b bytes.Buffer
		if json.Compact(&b, []byte(s)) != nil {
			return val{}, false
		}
		if html {
			s = b.String()
			b.Reset()
			json.HTMLEscape(&b, []byte(s))
		}
		return done(b.String(), rs[0].taint || rs[1].taint), true
	}
	if v.k != kConst || !plain(v.t) {
		return val{}, false
	}
	if s, ok := v.asStr(); ok {
		return done(jsonString(s, html), v.taint), true
	}
	if b, ok := v.asBool(); ok {
		return done(strconv.FormatBool(b), v.taint), true
	}
	if i, ok := v.asInt(); ok {
		return done(strconv.Itoa(i), v.taint), true
	}
	return val{}, false
}

// jsonUnmarshal handles a target that reads its own JSON or text.
func (in *interp) jsonUnmarshal(data, to val) (val, bool) {
	s, ok := in.conversion(data, types.Typ[types.String]).asStr()
	s = strings.TrimSpace(s)
	if !ok || s == "null" || to.k != kPtr {
		return val{}, false
	}
	if !json.Valid([]byte(s)) {
		return val{k: kErr, t: types.Universe.Lookup("error").Type(), taint: data.taint, ref: &errV{msg: unknown(types.Typ[types.String])}}, true
	}
	if m, r := in.method(to, "UnmarshalJSON"); m != nil {
		return in.callMethod(m, r, []val{in.conversion(strV(s), bytesType).withT(data.taint)})
	}
	var text string
	if m, r := in.method(to, "UnmarshalText"); m != nil && json.Unmarshal([]byte(s), &text) == nil && s[0] == '"' {
		return in.callMethod(m, r, []val{in.conversion(strV(text), bytesType).withT(data.taint)})
	}
	c := to.ref.(*cell)
	if b, isBasic := orNil(c.v.t).(*types.Basic); isBasic && b.Kind() == types.String && json.Unmarshal([]byte(s), &text) == nil {
		in.set(c, strV(text).withT(data.taint))
		return val{k: kNil}, true
	}
	return val{}, false
}

// sortSort runs a sort.Interface whose methods are declared in the program.
func (in *interp) sortSort(v val, stable bool) (val, bool) {
	call := func(name string, xs ...int) (val, bool) {
		m, r := in.method(v, name)
		if m == nil {
			return val{}, false
		}
		var as []val
		for _, x := range xs {
			as = append(as, constV(constant.MakeInt64(int64(x)), types.Typ[types.Int]))
		}
		return in.callMethod(m, r, as)
	}
	l, ok := call("Len")
	n, isInt := l.asInt()
	if !ok || !isInt || n > 64 {
		return val{}, false
	}
	less := func(i, j int) (bool, bool) {
		v, ok := call("Less", i, j)
		b, isB := v.asBool()
		if v.taint {
			ok = false // the order depends on the change: leave it open
		}
		return b, ok && isB
	}
	// Insertion sort is stable; an unstable sort may order ties differently,
	// so ties are refused there.
	for i := 1; i < n; i++ {
		for j := i; j > 0; j-- {
			a, ok1 := less(j, j-1)
			b, ok2 := less(j-1, j)
			if !ok1 || !ok2 || !a && !b && !stable {
				return val{}, false
			}
			if !a {
				break
			}
			if _, ok := call("Swap", j, j-1); !ok {
				return val{}, false
			}
		}
	}
	return in.none(), true
}

// ctxV is a context made by context.Background and context.WithValue.
type ctxV struct{ up, key, v val }

// ctxValue looks a key up the way context.Context.Value does.
func ctxValue(c, key val) (val, bool) {
	taint := false
	for {
		x, ok := c.ref.(*ctxV)
		if !ok {
			return val{}, false
		}
		taint = taint || c.taint
		if x.key.k == kUnknown {
			return val{k: kNil, taint: taint}, true
		}
		same := no
		if x.key.t != nil && key.t != nil && typeKey(x.key.t) == typeKey(key.t) {
			same = equal(x.key, key, false, 4)
		}
		switch same {
		case yes:
			return x.v.withT(taint), true
		case maybe:
			return val{}, false
		}
		c = x.up
	}
}

func (in *interp) requestCall(name string, r val, args []val) (val, bool) {
	ctx := field(r, "ctx")
	if ctx == nil {
		return val{}, false
	}
	switch name {
	case "Context":
		if ctx.v.k == kNil {
			return val{k: kHost, t: ctx.v.t, ref: &ctxV{}}, true
		}
		return ctx.v, ctx.v.k == kHost
	case "WithContext":
		n := &cell{copyVal(r.ref.(*cell).v)}
		out := val{k: kPtr, t: r.t, ref: n, taint: r.taint}
		field(out, "ctx").v = args[0]
		return out, true
	}
	return val{}, false
}
