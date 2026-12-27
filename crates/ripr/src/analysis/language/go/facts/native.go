package main

// Built-in functions, the standard-library calls whose results the evaluator
// can compute, and what each assertion actually observes.

import (
	"bytes"
	"errors"
	"fmt"
	"go/ast"
	"go/constant"
	"go/types"
	"html"
	"math"
	"math/bits"
	"net"
	"net/http"
	"net/url"
	"path"
	"path/filepath"
	"reflect"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"
)

func (in *interp) builtin(name string, args []val, x *ast.CallExpr, t types.Type, e *env) val {
	arg := func(i int) val {
		if i < len(args) {
			return args[i]
		}
		return unknown(nil)
	}
	switch name {
	case "len", "cap":
		v := arg(0)
		if v.k == kPtr {
			v = v.ref.(*cell).v
		}
		if s, ok := v.asStr(); ok {
			return constV(constant.MakeInt64(int64(len(s))), t).withT(v.taint)
		}
		if v.k == kNil {
			return constV(constant.MakeInt64(0), t).withT(v.taint)
		}
		switch r := v.ref.(type) {
		case *sliceV:
			n := r.len
			if name == "cap" {
				n = r.cap
			}
			return constV(constant.MakeInt64(int64(n)), t).withT(v.taint)
		case *mapV:
			if md, ok := r.c.v.ref.(*mapData); ok {
				return constV(constant.MakeInt64(int64(len(md.m))), t).withT(v.taint || r.c.v.taint)
			}
			return unknown(t).withT(v.taint || r.c.v.taint)
		}
		return unknown(t).withT(v.taint)
	case "append":
		return in.appendTo(arg(0), args, x, t)
	case "make":
		switch u := t.Underlying().(type) {
		case *types.Map:
			return val{k: kMap, t: t, ref: &mapV{&cell{val{k: kMap, ref: &mapData{m: map[string][2]val{}}}}}}
		case *types.Slice:
			n, ok := arg(1).asInt()
			c := n
			if len(args) > 2 {
				var ok2 bool
				c, ok2 = arg(2).asInt()
				ok = ok && ok2
			}
			if !ok || n < 0 || c > 1<<13 {
				return val{k: kUnknown, t: t, nn: true, taint: arg(1).taint}
			}
			s := &sliceV{len: n, cap: c}
			for i := 0; i < c; i++ {
				s.a = append(s.a, &cell{zero(u.Elem())})
			}
			return val{k: kSlice, t: t, ref: s, taint: arg(1).taint}
		}
		return val{k: kUnknown, t: t, nn: true}
	case "new":
		v := val{k: kPtr, t: t, ref: &cell{zero(arg(0).t)}}
		if arg(0).k != kUnknown {
			v.ref = &cell{copyVal(arg(0))}
		}
		return v
	case "copy":
		d, s := arg(0), arg(1)
		if str, ok := s.asStr(); ok {
			s = in.conversion(strV(str).withT(s.taint), types.NewSlice(types.Typ[types.Byte]))
		}
		dr, ok1 := d.ref.(*sliceV)
		sr, ok2 := s.ref.(*sliceV)
		if ok1 && ok2 {
			n := min(dr.len, sr.len)
			tmp := make([]val, n)
			for i := range tmp {
				tmp[i] = sr.a[sr.off+i].v
			}
			for i := range tmp {
				in.set(dr.a[dr.off+i], tmp[i].withT(s.taint))
			}
			return intV(int64(n)).withT(d.taint || s.taint)
		}
		in.escape(d)
		return unknown(t).withT(d.taint || s.taint)
	case "delete":
		if m, ok := arg(0).ref.(*mapV); ok {
			md, ok1 := m.c.v.ref.(*mapData)
			k, ok2 := keyOf(in.convert(arg(1), in.typeOf(x.Args[0]).Underlying().(*types.Map).Key()))
			if !ok1 || !ok2 {
				in.set(m.c, unknown(nil).withT(arg(1).taint))
				return val{k: kTuple, ref: []val{}}
			}
			n := &mapData{m: map[string][2]val{}}
			for _, a := range md.keys {
				if a != k {
					n.keys = append(n.keys, a)
					n.m[a] = md.m[a]
				}
			}
			in.set(m.c, val{k: kMap, ref: n, taint: m.c.v.taint})
		}
	case "clear":
		in.escape(arg(0))
	case "panic":
		if in.tctl > 0 {
			in.mayFail = true
		}
		in.panicV = val{k: kUnknown, nn: true, t: x0(args), taint: in.tctl > 0 || deepTaint(arg(0))}
		if v := arg(0); v.k == kConst || v.k == kErr || v.k == kPtr {
			v.taint = in.tctl > 0 || v.taint
			in.panicV = v
		}
		panic(unwind{cPanic})
	case "recover":
		v := in.panicV
		if v.k != kNil {
			in.recov = true
			in.panicV = val{k: kNil}
		}
		return v
	case "min", "max":
		best := arg(0)
		for _, a := range args[1:] {
			if best.k != kConst || a.k != kConst {
				return unknown(t).withT(deepTaint(tuple(args)))
			}
			less := constant.Compare(a.c, tokLSS, best.c)
			if less == (name == "min") {
				a.taint = a.taint || best.taint
				best = a
			} else {
				best.taint = a.taint || best.taint
			}
		}
		return best
	case "print", "println", "close":
	default:
		return unknown(t).withT(deepTaint(tuple(args)))
	}
	return val{k: kTuple, ref: []val{}}
}

func x0(args []val) types.Type {
	if len(args) > 0 {
		return args[0].t
	}
	return nil
}

func (in *interp) appendTo(base val, args []val, x *ast.CallExpr, t types.Type) val {
	s, ok := base.ref.(*sliceV)
	taint := base.taint
	if !ok {
		if base.k != kNil {
			for _, a := range args[1:] {
				in.escape(a)
				taint = taint || deepTaint(a)
			}
			return val{k: kUnknown, t: t, taint: taint}
		}
		s = &sliceV{}
	}
	var add []val
	if x.Ellipsis.IsValid() && len(args) == 2 {
		y := args[1]
		if str, ok := y.asStr(); ok {
			y = in.conversion(strV(str).withT(y.taint), types.NewSlice(types.Typ[types.Byte]))
		}
		r, ok := y.ref.(*sliceV)
		if !ok && y.k != kNil {
			return val{k: kUnknown, t: t, taint: taint || deepTaint(y)}
		}
		if ok {
			for i := 0; i < r.len; i++ {
				add = append(add, r.a[r.off+i].v)
			}
		}
		taint = taint || y.taint
	} else {
		add = args[1:]
	}
	el := t.Underlying().(*types.Slice)
	if len(add) == 0 {
		return base.withT(taint)
	}
	if s.len+len(add) > 1<<14 {
		return val{k: kUnknown, t: t, nn: true, taint: taint}
	}
	if in.tctl > 0 {
		taint = true
	}
	if s.len+len(add) <= s.cap && s.off+s.len+len(add) <= len(s.a) {
		for i, a := range add {
			in.set(s.a[s.off+s.len+i], copyVal(in.convert(a, el.Elem())))
		}
		return val{k: kSlice, t: t, taint: taint, ref: &sliceV{a: s.a, off: s.off, len: s.len + len(add), cap: s.cap}}
	}
	n := &sliceV{}
	for i := 0; i < s.len; i++ {
		n.a = append(n.a, &cell{s.a[s.off+i].v})
	}
	for _, a := range add {
		n.a = append(n.a, &cell{copyVal(in.convert(a, el.Elem()))})
	}
	n.len, n.cap = len(n.a), len(n.a)
	return val{k: kSlice, t: t, taint: taint, ref: n}
}

// natives are pure functions run on concrete arguments as they are.
var natives = map[string]any{
	"strings.Contains": strings.Contains, "strings.ContainsAny": strings.ContainsAny, "strings.ContainsRune": strings.ContainsRune,
	"strings.Count": strings.Count, "strings.EqualFold": strings.EqualFold, "strings.Fields": strings.Fields,
	"strings.HasPrefix": strings.HasPrefix, "strings.HasSuffix": strings.HasSuffix, "strings.Index": strings.Index,
	"strings.IndexAny": strings.IndexAny, "strings.IndexByte": strings.IndexByte, "strings.IndexRune": strings.IndexRune,
	"strings.Join": strings.Join, "strings.LastIndex": strings.LastIndex, "strings.LastIndexByte": strings.LastIndexByte, "strings.LastIndexAny": strings.LastIndexAny,
	"strings.Repeat": repeat, "strings.Replace": strings.Replace, "strings.ReplaceAll": strings.ReplaceAll,
	"strings.Split": strings.Split, "strings.SplitN": strings.SplitN, "strings.SplitAfter": strings.SplitAfter, "strings.Title": strings.Title,
	"strings.ToLower": strings.ToLower, "strings.ToUpper": strings.ToUpper, "strings.Trim": strings.Trim,
	"strings.TrimLeft": strings.TrimLeft, "strings.TrimPrefix": strings.TrimPrefix, "strings.TrimRight": strings.TrimRight,
	"strings.TrimSpace": strings.TrimSpace, "strings.TrimSuffix": strings.TrimSuffix, "strings.Compare": strings.Compare,
	"strings.Cut": strings.Cut, "strings.CutPrefix": strings.CutPrefix, "strings.CutSuffix": strings.CutSuffix,
	"strconv.Itoa": strconv.Itoa, "strconv.Atoi": strconv.Atoi, "strconv.ParseBool": strconv.ParseBool,
	"strconv.ParseInt": strconv.ParseInt, "strconv.ParseUint": strconv.ParseUint, "strconv.ParseFloat": strconv.ParseFloat,
	"strconv.Quote": strconv.Quote, "strconv.Unquote": strconv.Unquote, "strconv.FormatInt": strconv.FormatInt,
	"strconv.FormatBool": strconv.FormatBool, "strconv.FormatUint": strconv.FormatUint, "strconv.FormatFloat": strconv.FormatFloat,
	"unicode.IsLetter": unicode.IsLetter, "unicode.IsDigit": unicode.IsDigit, "unicode.IsSpace": unicode.IsSpace,
	"unicode.IsUpper": unicode.IsUpper, "unicode.IsLower": unicode.IsLower, "unicode.ToUpper": unicode.ToUpper,
	"unicode.ToLower": unicode.ToLower, "unicode.IsPunct": unicode.IsPunct, "unicode.IsNumber": unicode.IsNumber,
	"unicode.IsControl": unicode.IsControl, "unicode.IsPrint": unicode.IsPrint,
	"unicode/utf8.RuneCountInString": utf8.RuneCountInString, "unicode/utf8.ValidString": utf8.ValidString, "unicode/utf8.RuneLen": utf8.RuneLen,
	"unicode/utf8.DecodeRuneInString": utf8.DecodeRuneInString, "unicode/utf8.RuneCount": utf8.RuneCount, "unicode/utf8.Valid": utf8.Valid,
	"regexp.QuoteMeta": regexp.QuoteMeta, "path.Join": path.Join, "path.Base": path.Base, "path.Dir": path.Dir, "path.Ext": path.Ext, "path.Clean": path.Clean, "path.IsAbs": path.IsAbs,
	"path/filepath.Base": filepath.Base, "path/filepath.Ext": filepath.Ext,
	"path/filepath.Clean": filepath.Clean, "path/filepath.Dir": filepath.Dir, "path/filepath.Join": filepath.Join, "path/filepath.IsAbs": filepath.IsAbs,
	"path/filepath.Split": filepath.Split, "path/filepath.FromSlash": filepath.FromSlash, "path/filepath.ToSlash": filepath.ToSlash,
	"path/filepath.Rel": filepath.Rel, "path/filepath.Match": filepath.Match, "path/filepath.VolumeName": filepath.VolumeName, "path/filepath.SplitList": filepath.SplitList,
	"path.Split": path.Split, "path.Match": path.Match,
	"strings.ToTitle": strings.ToTitle, "strings.SplitAfterN": strings.SplitAfterN, "strings.ToValidUTF8": strings.ToValidUTF8,
	"net/http.StatusText": http.StatusText, "net/http.CanonicalHeaderKey": http.CanonicalHeaderKey, "net/textproto.CanonicalMIMEHeaderKey": http.CanonicalHeaderKey,
	"net/url.QueryEscape": url.QueryEscape, "net/url.QueryUnescape": url.QueryUnescape, "net/url.PathEscape": url.PathEscape, "net/url.PathUnescape": url.PathUnescape,
	"net.JoinHostPort": net.JoinHostPort, "html.EscapeString": html.EscapeString, "html.UnescapeString": html.UnescapeString,
	"math/bits.LeadingZeros64": bits.LeadingZeros64, "math/bits.TrailingZeros64": bits.TrailingZeros64, "math/bits.OnesCount64": bits.OnesCount64, "math/bits.Len64": bits.Len64, "math/bits.Len": bits.Len,
	"math.IsNaN": math.IsNaN, "math.IsInf": math.IsInf, "math.Abs": math.Abs, "math.Floor": math.Floor, "math.Ceil": math.Ceil,
	"math.Round": math.Round, "math.Trunc": math.Trunc, "math.Pow": math.Pow, "math.Sqrt": math.Sqrt, "math.Max": math.Max,
	"math.Min": math.Min, "math.Mod": math.Mod, "math.Log10": math.Log10, "math.Log": math.Log, "math.Pow10": math.Pow10,
	"bytes.Equal": bytes.Equal, "bytes.Contains": bytes.Contains, "bytes.HasPrefix": bytes.HasPrefix, "bytes.HasSuffix": bytes.HasSuffix,
	"bytes.TrimSpace": bytes.TrimSpace, "bytes.Index": bytes.Index, "bytes.IndexByte": bytes.IndexByte, "bytes.ToLower": bytes.ToLower,
	"bytes.ToUpper": bytes.ToUpper, "bytes.TrimPrefix": bytes.TrimPrefix, "bytes.TrimSuffix": bytes.TrimSuffix, "bytes.LastIndex": bytes.LastIndex, "bytes.Count": bytes.Count, "bytes.EqualFold": bytes.EqualFold, "bytes.Compare": bytes.Compare,
}

func repeat(s string, n int) string {
	if n < 0 || n*len(s) > 1<<16 {
		panic("too large")
	}
	return strings.Repeat(s, n)
}

// purePkgs hold functions that neither keep nor change their arguments.
var purePkgs = map[string]bool{"strings": true, "strconv": true, "unicode": true, "unicode/utf8": true, "math": true, "path": true,
	"path/filepath": true, "errors": true, "bytes": true, "math/bits": true, "cmp": true, "regexp": true, "time": true, "net/url": true, "html": true}

func pure(f *types.Func) bool {
	if f.Pkg() == nil {
		return true
	}
	if f.Pkg().Path() == "fmt" {
		return strings.HasPrefix(f.Name(), "S") && !strings.HasPrefix(f.Name(), "Sscan") || f.Name() == "Errorf"
	}
	sig := f.Type().(*types.Signature)
	for i := 0; i < sig.Params().Len(); i++ {
		if _, isFn := sig.Params().At(i).Type().Underlying().(*types.Signature); isFn {
			return false
		}
	}
	if f.Pkg().Path() == "reflect" {
		return f.Name() == "TypeOf" || f.Name() == "DeepEqual"
	}
	if f.Pkg().Path() == "errors" && f.Name() == "As" {
		return false
	}
	return purePkgs[f.Pkg().Path()] && (sig.Recv() == nil || f.Pkg().Path() == "time" || f.Pkg().Path() == "regexp")
}

func toNative(v val, t reflect.Type) (r reflect.Value, ok bool) {
	r = reflect.New(t).Elem()
	switch t.Kind() {
	case reflect.String:
		s, ok := v.asStr()
		r.SetString(s)
		return r, ok
	case reflect.Bool:
		b, ok := v.asBool()
		r.SetBool(b)
		return r, ok
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64:
		i, ok := v.asInt()
		r.SetInt(int64(i))
		return r, ok
	case reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64:
		if v.k != kConst || v.c.Kind() != constant.Int {
			return r, false
		}
		u, ok := constant.Uint64Val(v.c)
		r.SetUint(u)
		return r, ok
	case reflect.Float64:
		if v.k != kConst {
			return r, false
		}
		f, _ := constant.Float64Val(constant.ToFloat(v.c))
		r.SetFloat(f)
		return r, true
	case reflect.Slice:
		if v.k == kNil {
			return r, true
		}
		s, ok := v.ref.(*sliceV)
		if !ok {
			return r, false
		}
		r.Set(reflect.MakeSlice(t, s.len, s.len))
		for i := 0; i < s.len; i++ {
			e, ok := toNative(s.a[s.off+i].v, t.Elem())
			if !ok {
				return r, false
			}
			r.Index(i).Set(e)
		}
		return r, true
	}
	return r, false
}

func fromNative(r reflect.Value, t types.Type) val {
	switch r.Kind() {
	case reflect.String:
		return constV(constant.MakeString(r.String()), t)
	case reflect.Bool:
		return constV(constant.MakeBool(r.Bool()), t)
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64:
		return constV(constant.MakeInt64(r.Int()), t)
	case reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64:
		return constV(constant.MakeUint64(r.Uint()), t)
	case reflect.Float64:
		if f := r.Float(); math.IsNaN(f) || math.IsInf(f, 0) {
			return unknown(t)
		}
		return fit(constant.MakeFloat64(r.Float()), t)
	case reflect.Slice:
		if r.IsNil() {
			return val{k: kNil, t: t}
		}
		s := &sliceV{len: r.Len(), cap: r.Len()}
		for i := 0; i < r.Len(); i++ {
			s.a = append(s.a, &cell{fromNative(r.Index(i), t.Underlying().(*types.Slice).Elem())})
		}
		return val{k: kSlice, t: t, ref: s}
	case reflect.Interface:
		if r.IsNil() {
			return val{k: kNil}
		}
		if err, ok := r.Interface().(error); ok {
			return val{k: kErr, t: t, ref: nativeErr(err)}
		}
	}
	return unknown(t)
}

func callNative(f any, args []val, t types.Type) (out val, ok bool) {
	defer func() {
		if recover() != nil {
			ok = false
		}
	}()
	fv := reflect.ValueOf(f)
	ft := fv.Type()
	taint := false
	var in []reflect.Value
	for i, a := range args {
		if i >= ft.NumIn() {
			return out, false
		}
		r, ok := toNative(a, ft.In(i))
		if !ok {
			return out, false
		}
		taint = taint || deepTaint(a)
		in = append(in, r)
	}
	var rs []reflect.Value
	if ft.IsVariadic() {
		rs = fv.CallSlice(in)
	} else {
		rs = fv.Call(in)
	}
	vals := make([]val, len(rs))
	for i, r := range rs {
		rt := t
		if tup, ok := t.(*types.Tuple); ok {
			rt = tup.At(i).Type()
		}
		vals[i] = fromNative(r, rt).withT(taint)
	}
	return tuple(vals), true
}

// format renders fmt verbs over values whose text is certain.
func (in *interp) format(f string, args val, ln int) (val, []val) {
	var xs []any
	var wraps []val
	taint := deepTaint(args)
	bad := false
	if s, ok := args.ref.(*sliceV); ok {
		for i := 0; i < s.len; i++ {
			v := s.a[s.off+i].v
			if v.k != kErr {
				for _, name := range []string{"Error", "String"} {
					if m, r := in.method(v, name); m != nil {
						if name == "Error" {
							wraps = append(wraps, v)
						}
						txt, _ := in.callMethod(m, r, nil)
						taint = taint || txt.taint
						v = txt
						break
					}
				}
			}
			switch {
			case v.k == kErr:
				wraps = append(wraps, v)
				if m, ok := v.ref.(*errV).msg.asStr(); ok {
					xs = append(xs, errors.New(m))
				} else {
					bad = true
				}
			case v.k == kConst && plain(v.t):
				var x any
				switch v.c.Kind() {
				case constant.String:
					x = constant.StringVal(v.c)
				case constant.Bool:
					x = constant.BoolVal(v.c)
				case constant.Int:
					i, ok := constant.Int64Val(v.c)
					bad = bad || !ok
					x = i
				default:
					x, _ = constant.Float64Val(v.c)
				}
				xs = append(xs, x)
			case v.k == kNil && v.t == nil:
				xs = append(xs, nil)
			default:
				if v.k == kUnknown && v.t != nil && types.IsInterface(v.t) {
					wraps = append(wraps, v)
				}
				in.lostText(v)
				bad = true
			}
		}
	} else if args.k != kNil {
		bad = true
	}
	if bad || strings.Contains(f, "%T") || strings.Contains(f, "%#") || strings.Contains(f, "%p") {
		return unknown(types.Typ[types.String]).withT(taint), wraps
	}
	switch ln {
	case 1:
		return strV(fmt.Sprintln(xs...)).withT(taint), wraps
	case 2:
		return strV(fmt.Sprint(xs...)).withT(taint), wraps
	}
	return strV(fmt.Sprintf(strings.ReplaceAll(f, "%w", "%v"), xs...)).withT(taint), wraps
}

// lostText accounts for String and Error methods that formatting may call.
func (in *interp) lostText(v val) {
	if n := namedOf(orNil(v.t)); n != nil && n.Obj().Pkg() != nil {
		calls, bounded := in.calls, in.bounded
		in.calls, in.bounded = []string{"String", "Error", "Format", "GoString"}, true
		in.loseType(n)
		in.calls, in.bounded = calls, bounded
	} else if v.k == kUnknown {
		in.lostDyn["String"], in.lostDyn["Error"] = true, true
	}
}

func plain(t types.Type) bool {
	if t == nil {
		return true
	}
	if n, ok := types.Unalias(t).(*types.Named); ok {
		return n.NumMethods() == 0
	}
	return true
}

func (in *interp) write(w val, text val) bool {
	p, ok := w.ref.(*cell)
	if !ok {
		return false
	}
	s, ok := p.v.ref.(*structV)
	if !ok || s.buf == nil {
		return false
	}
	in.set(s.buf, concat(s.buf.v, text))
	return true
}

func concat(a, b val) val {
	x, ok1 := a.asStr()
	y, ok2 := b.asStr()
	t := a.taint || b.taint
	if !ok1 || !ok2 || len(x)+len(y) > 1<<16 {
		return unknown(types.Typ[types.String]).withT(t)
	}
	return strV(x + y).withT(t)
}

func (in *interp) none() val { return val{k: kTuple, ref: []val{}} }

func (in *interp) native(f *types.Func, recv *val, args []val, t types.Type) (val, bool) {
	if f.Pkg() == nil {
		return val{}, false
	}
	p := f.Pkg().Path()
	name := p + "." + f.Name()
	arg := func(i int) val {
		if i < len(args) {
			return args[i]
		}
		return unknown(nil)
	}
	if recv == nil {
		if fn := natives[name]; fn != nil {
			if v, ok := callNative(fn, args, t); ok {
				return v, true
			}
			return in.opaque(args, false, t, false), true
		}
	}
	switch {
	case p == "testing":
		return in.testing(f, recv, args, t)
	case strings.HasSuffix(p, "testify/assert") || strings.HasSuffix(p, "testify/require"):
		return in.testify(f, recv, args, t), true
	case recv != nil && isTextBuffer(orNil(recv.t)):
		return in.buffer(f.Name(), *recv, args, t)
	}
	errOf := func(msg val, wrap []val) val {
		return val{k: kErr, t: types.Universe.Lookup("error").Type(), ref: &errV{msg: msg, wrap: wrap}}
	}
	if v, ok := in.higher(name, recv, args, t); ok {
		return v, true
	}
	if v, ok := in.stdlib(name, recv, args, t); ok {
		return v, true
	}
	switch name {
	case "errors.New":
		return errOf(arg(0), nil), true
	case "fmt.Errorf":
		s, ok := arg(0).asStr()
		msg, wraps := in.format(s, arg(1), 0)
		if !ok {
			msg = unknown(types.Typ[types.String]).withT(arg(0).taint)
		}
		if !strings.Contains(s, "%w") {
			wraps = nil
		}
		return errOf(msg.withT(arg(0).taint), wraps), true
	case "errors.Is":
		return triVal(in.errIs(arg(0), arg(1), 6), deepTaint(arg(0)) || deepTaint(arg(1))), true
	case "os.IsNotExist", "os.IsExist", "os.IsPermission":
		// These look inside one standard error type and compare directly.
		if v, ok := in.osErr(arg(0), strings.TrimPrefix(name, "os.Is")); ok {
			return v, true
		}
	case "errors.Unwrap":
		if ev, ok := arg(0).ref.(*errV); ok && len(ev.wrap) == 1 {
			return ev.wrap[0], true
		} else if ok && len(ev.wrap) == 0 && ev.msg.k == kConst {
			return val{k: kNil}, true
		}
	case "fmt.Sprintf":
		if s, ok := arg(0).asStr(); ok {
			v, _ := in.format(s, arg(1), 0)
			return v.withT(arg(0).taint), true
		}
	case "fmt.Sprint":
		v, _ := in.format("", arg(0), 2)
		return v, true
	case "fmt.Sprintln":
		v, _ := in.format("", arg(0), 1)
		return v, true
	case "fmt.Print", "fmt.Println", "fmt.Printf":
		v := val{}
		switch f.Name() {
		case "Printf":
			s, ok := arg(0).asStr()
			v, _ = in.format(s, arg(1), 0)
			if !ok {
				v = unknown(types.Typ[types.String]).withT(arg(0).taint)
			}
		case "Println":
			v, _ = in.format("", arg(0), 1)
		default:
			v, _ = in.format("", arg(0), 2)
		}
		in.set(in.stdout, concat(in.stdout.v, v))
		return in.opaque(nil, false, t, false), true
	case "fmt.Fprint", "fmt.Fprintln", "fmt.Fprintf":
		v := val{}
		switch f.Name() {
		case "Fprintf":
			s, ok := arg(1).asStr()
			v, _ = in.format(s, arg(2), 0)
			if !ok {
				v = unknown(types.Typ[types.String]).withT(arg(1).taint)
			}
		case "Fprintln":
			v, _ = in.format("", arg(1), 1)
		default:
			v, _ = in.format("", arg(1), 2)
		}
		if in.writeTo(arg(0), v) {
			return in.opaque(nil, false, t, false), true
		}
	case "io.WriteString":
		if in.writeTo(arg(0), arg(1)) {
			return in.opaque(nil, false, t, false), true
		}
	case "reflect.DeepEqual":
		return triVal(equal(arg(0), arg(1), true, 10), deepTaint(arg(0)) || deepTaint(arg(1))), true
	case "github.com/google/go-cmp/cmp.Equal", "github.com/google/go-cmp/cmp.Diff":
		r := equal(arg(0), arg(1), true, 10)
		taint := deepTaint(arg(0)) || deepTaint(arg(1))
		if arg(2).k != kNil {
			r = maybe
		}
		if f.Name() == "Equal" {
			return triVal(r, taint), true
		}
		switch r {
		case yes:
			return strV("").withT(taint), true
		case no:
			return strV("(a difference)").withT(taint), true
		}
		return unknown(types.Typ[types.String]).withT(taint), true
	case "os.Exit", "log.Fatal", "log.Fatalf", "log.Fatalln", "runtime.Goexit":
		panic(unwind{cStop})
	case "sort.Strings", "sort.Ints", "slices.Sort":
		return in.sortPlain(arg(0))
	case "slices.Contains", "slices.Index":
		if s, ok := arg(0).ref.(*sliceV); ok || arg(0).k == kNil {
			r, at := no, -1
			for i := 0; ok && i < s.len; i++ {
				q := equal(s.a[s.off+i].v, arg(1), false, 6)
				if q == maybe {
					r = maybe
					break
				}
				if q == yes {
					r, at = yes, i
					break
				}
			}
			taint := deepTaint(arg(0)) || deepTaint(arg(1))
			if f.Name() == "Contains" {
				return triVal(r, taint), true
			}
			if r != maybe {
				return intV(int64(at)).withT(taint), true
			}
		}
	case "slices.Equal":
		return triVal(sliceEq(arg(0), arg(1)), deepTaint(arg(0)) || deepTaint(arg(1))), true
	}
	return val{}, false
}

func sliceEq(a, b val) tri {
	x, ok1 := a.ref.(*sliceV)
	y, ok2 := b.ref.(*sliceV)
	if a.k == kNil {
		x, ok1 = &sliceV{}, true
	}
	if b.k == kNil {
		y, ok2 = &sliceV{}, true
	}
	if !ok1 || !ok2 {
		return maybe
	}
	return equal(val{k: kSlice, ref: x}, val{k: kSlice, ref: y}, true, 6)
}

// sentinelName gives one name to an error variable that two packages export.
func sentinelName(pkg, name string) string {
	if pkg == "os" && (name == "ErrNotExist" || name == "ErrExist" || name == "ErrPermission" || name == "ErrInvalid" || name == "ErrClosed") {
		pkg = "io/fs"
	}
	return pkg + "." + name
}

func sameErr(a, b val) bool {
	x, y := a.ref.(*errV), b.ref.(*errV)
	return x == y || x.sentinel != "" && x.sentinel == y.sentinel
}

// nativeErr describes an error a standard function returned.
func nativeErr(err error) *errV {
	e := &errV{msg: strV(err.Error())}
	for sentinel, name := range map[error]string{strconv.ErrRange: "strconv.ErrRange", strconv.ErrSyntax: "strconv.ErrSyntax", path.ErrBadPattern: "path.ErrBadPattern"} {
		if errors.Is(err, sentinel) {
			e.wrap = []val{{k: kErr, t: types.Universe.Lookup("error").Type(), ref: &errV{msg: strV(sentinel.Error()), sentinel: name}}}
		}
	}
	return e
}

func (in *interp) osErr(err val, kind string) (val, bool) {
	taint := deepTaint(err)
	if inner, ok := wrapped(err); ok {
		err = inner
	}
	if isNil(err) == yes {
		return boolV(false).withT(taint), true
	}
	want := map[string]string{"NotExist": "ErrNotExist", "Exist": "ErrExist", "Permission": "ErrPermission"}[kind]
	if err.k != kErr {
		return val{}, false
	}
	e := err.ref.(*errV)
	if e.sentinel != "" {
		return boolV(e.sentinel == "io/fs."+want).withT(taint), true
	}
	return boolV(false).withT(taint), e.msg.k == kConst
}

// errIs follows the chain errors.Is follows.
func (in *interp) errIs(err, target val, depth int) tri {
	if isNil(err) == yes {
		return isNil(target)
	}
	if depth == 0 || target.k != kErr {
		return maybe
	}
	if err.k == kErr {
		if sameErr(err, target) {
			return yes
		}
		r := no
		for _, w := range err.ref.(*errV).wrap {
			r = max(r, in.errIs(w, target, depth-1))
		}
		return r
	}
	if err.k != kPtr && err.k != kStruct {
		return maybe
	}
	if inner, ok := wrapped(err); ok {
		return in.errIs(inner, target, depth-1)
	}
	n := namedOf(orNil(err.t))
	if n == nil || in.g.p.list[pathOf(n)] == nil {
		return maybe
	}
	if m, _, _ := types.LookupFieldOrMethod(err.t, true, n.Obj().Pkg(), "Is"); m != nil {
		return maybe
	}
	if m, _, _ := types.LookupFieldOrMethod(err.t, true, n.Obj().Pkg(), "Unwrap"); m == nil {
		return no
	}
	if m, recv := in.method(err, "Unwrap"); m != nil {
		if v, ok := in.callMethod(m, recv, nil); ok && v.k != kTuple && v.k != kSlice {
			if isNil(v) == yes {
				return no
			}
			return in.errIs(v, target, depth-1)
		}
	}
	return maybe
}

func pathOf(n *types.Named) string {
	if n.Obj().Pkg() == nil {
		return ""
	}
	return n.Obj().Pkg().Path()
}

// wrapped gives the Err field of the standard error types that have one.
func wrapped(v val) (val, bool) {
	n := namedOf(orNil(v.t))
	if n == nil {
		return val{}, false
	}
	switch pathOf(n) + "." + n.Obj().Name() {
	case "io/fs.PathError", "os.LinkError", "os.SyscallError", "strconv.NumError", "net/url.Error":
	default:
		return val{}, false
	}
	if v.k == kPtr {
		v = v.ref.(*cell).v
	}
	s, ok := v.ref.(*structV)
	st, ok2 := n.Underlying().(*types.Struct)
	if !ok || !ok2 {
		return val{}, false
	}
	for i := 0; i < st.NumFields() && i < len(s.f); i++ {
		if st.Field(i).Name() == "Err" {
			return s.f[i].v, true
		}
	}
	return val{}, false
}

func (in *interp) buffer(name string, r val, args []val, t types.Type) (val, bool) {
	p, ok := r.ref.(*cell)
	if !ok {
		return val{}, false
	}
	s, ok := p.v.ref.(*structV)
	if !ok || s.buf == nil {
		return val{}, false
	}
	switch name {
	case "WriteString":
		in.set(s.buf, concat(s.buf.v, args[0]))
	case "WriteByte", "WriteRune":
		n, ok := args[0].asInt()
		v := unknown(types.Typ[types.String]).withT(args[0].taint)
		if ok && name == "WriteByte" {
			v = strV(string([]byte{byte(n)})).withT(args[0].taint)
		} else if ok {
			v = strV(string(rune(n))).withT(args[0].taint)
		}
		in.set(s.buf, concat(s.buf.v, v))
	case "Write":
		in.set(s.buf, concat(s.buf.v, in.conversion(args[0], types.Typ[types.String])))
	case "String":
		return s.buf.v, true
	case "Bytes":
		return in.conversion(s.buf.v, t), true
	case "Len":
		if x, ok := s.buf.v.asStr(); ok {
			return intV(int64(len(x))).withT(s.buf.v.taint), true
		}
		return unknown(t).withT(s.buf.v.taint), true
	case "Reset":
		in.set(s.buf, strV(""))
		return in.none(), true
	case "Grow":
		return in.none(), true
	default:
		in.set(s.buf, unknown(types.Typ[types.String]).withT(s.buf.v.taint))
		return in.opaque(args, s.buf.v.taint, t, true), true
	}
	return in.opaque(nil, false, t, false), true
}

// fail records a reported test failure at this point.
func (in *interp) fail(stop bool) {
	in.sawFail = true
	if in.maybe == 0 {
		if !in.failed {
			in.failAt = append(append([]string{}, in.trail...), strings.Join(in.kase, "/"))
		}
		in.failed = true
	} else if in.tctl > 0 {
		in.mayFail = true
	}
	if stop {
		panic(unwind{cFail})
	}
}

// failCall handles testing.TB used through an interface.
func (in *interp) failCall(f *types.Func, recv *val, args []val) bool {
	if f.Pkg() == nil || f.Pkg().Path() != "testing" {
		// A local interface such as `type TestingT interface{ Errorf(...) }`.
		if recv == nil || recv.k != kT {
			return false
		}
	}
	_, ok := in.testing(f, recv, args, types.NewTuple())
	return ok
}

func (in *interp) testing(f *types.Func, recv *val, args []val, t types.Type) (val, bool) {
	switch f.Name() {
	case "Error", "Errorf", "Fail":
		in.fail(false)
	case "Fatal", "Fatalf", "FailNow":
		in.fail(true)
	case "Skip", "Skipf", "SkipNow":
		panic(unwind{cStop})
	case "Log", "Logf", "Helper", "Parallel", "Setenv", "Chdir", "ReportAllocs", "ResetTimer", "StopTimer", "StartTimer":
	case "Cleanup":
		in.loseFunc(args[0])
	case "Name":
		if recv != nil && recv.k == kT {
			return strV(recv.ref.(*testV).name), true
		}
		return unknown(t), true
	case "Run":
		if len(args) != 2 {
			return val{}, false
		}
		name, ok := args[0].asStr()
		if !ok {
			name = "?"
		}
		fv, ok := args[1].ref.(*funcV)
		if !ok {
			return val{}, false
		}
		in.kase = append(in.kase, "t.Run "+strconv.Quote(name))
		c := in.guard(func() ctl {
			sub := []val{{k: kT, t: recvType(recv), ref: &testV{name}}}
			sig, _ := args[1].t.Underlying().(*types.Signature)
			if fv.lit != nil {
				in.invoke(fv.own, fv.u, fv.lit.Type, nil, fv.lit.Body, fv.env, nil, sub, sig)
			} else if n := in.g.fns[funcID(fv.fn)]; n != nil {
				in.invoke(n, n.u, n.decl.Type, n.decl.Recv, n.decl.Body, nil, fv.recv, sub, sig)
			} else {
				in.lose(funcID(fv.fn), "t.Run")
			}
			return cNext
		})
		in.kase = in.kase[:len(in.kase)-1]
		if c == cPanic {
			panic(unwind{c})
		}
		return unknown(t), true
	case "Add":
		if recv != nil && recv.k == kT {
			in.seeds = append(in.seeds, args)
		}
	case "Fuzz":
		return in.fuzz(args), true
	case "Context":
		return val{k: kUnknown, t: t, nn: true}, true
	default:
		return in.opaque(args, false, t, true), true
	}
	return in.none(), true
}

func recvType(r *val) types.Type {
	if r != nil {
		return r.t
	}
	return nil
}

// fuzz runs the target on its declared seeds. Generated inputs are not
// modelled, so a fuzz target never supports "no input does this" beyond the
// seeds `go test` runs.
func (in *interp) fuzz(args []val) val {
	fv, ok := args[0].ref.(*funcV)
	if !ok || fv.lit == nil {
		in.loseFunc(args[0])
		return in.none()
	}
	for i, seed := range in.seeds {
		if len(seed) != 1 {
			break
		}
		s, ok := seed[0].ref.(*sliceV)
		if !ok {
			continue
		}
		vals := []val{{k: kT, ref: &testV{"seed"}}}
		for j := 0; j < s.len; j++ {
			vals = append(vals, s.a[s.off+j].v)
		}
		in.kase = append(in.kase, "seed#"+strconv.Itoa(i))
		in.guard(func() ctl {
			sig, _ := args[0].t.Underlying().(*types.Signature)
			in.invoke(fv.own, fv.u, fv.lit.Type, nil, fv.lit.Body, fv.env, nil, vals, sig)
			return cNext
		})
		in.kase = in.kase[:len(in.kase)-1]
	}
	return in.none()
}

// testify models what each assertion observes. An existence check on an error
// sees only whether it is nil; an equality check sees the whole value.
func (in *interp) testify(f *types.Func, recv *val, args []val, t types.Type) val {
	name := f.Name()
	stop := strings.HasSuffix(f.Pkg().Path(), "require")
	if name == "New" {
		return val{k: kUnknown, t: t, nn: true}
	}
	if recv == nil && len(args) > 0 {
		args = args[1:]
	}
	if n := len(args); n > 0 && f.Type().(*types.Signature).Variadic() {
		args = args[:n-1]
	}
	if strings.HasSuffix(name, "f") && name != "Implementsf" && len(args) > 0 {
		if _, isMsg := args[len(args)-1].asStr(); isMsg {
			args = args[:len(args)-1]
			name = strings.TrimSuffix(name, "f")
		}
	}
	at := func(i int) val {
		if i < len(args) {
			return args[i]
		}
		return unknown(nil)
	}
	deep := func(i int) bool { return deepTaint(at(i)) }
	r, taint := maybe, false
	flip := func(x tri) tri { return -x }
	b := func(v val) tri {
		if x, ok := v.asBool(); ok {
			return triOf(x)
		}
		return maybe
	}
	size := func(v val) (int, bool) {
		n := in.builtin("len", []val{v}, nil, types.Typ[types.Int], nil)
		return n.asInt()
	}
	switch name {
	case "Equal", "EqualValues", "Exactly", "JSONEq", "YAMLEq":
		r, taint = equal(at(0), at(1), true, 10), deep(0) || deep(1)
		if name != "Equal" && r == no {
			r = maybe
		}
	case "NotEqual", "NotEqualValues":
		r, taint = flip(equal(at(0), at(1), true, 10)), deep(0) || deep(1)
	case "Same":
		r, taint = equal(at(0), at(1), false, 4), deep(0) || deep(1)
	case "True":
		r, taint = b(at(0)), at(0).taint
	case "False":
		r, taint = flip(b(at(0))), at(0).taint
	case "Nil", "NoError":
		r, taint = isNil(at(0)), at(0).taint
	case "NotNil", "Error":
		r, taint = flip(isNil(at(0))), at(0).taint
	case "ErrorIs":
		r, taint = in.errIs(at(0), at(1), 6), deep(0) || deep(1)
	case "NotErrorIs":
		r, taint = flip(in.errIs(at(0), at(1), 6)), deep(0) || deep(1)
	case "EqualError", "ErrorContains":
		taint = deep(0) || deep(1)
		if ev, ok := at(0).ref.(*errV); ok {
			m, ok1 := ev.msg.asStr()
			w, ok2 := at(1).asStr()
			if ok1 && ok2 {
				r = triOf(m == w || name == "ErrorContains" && strings.Contains(m, w))
			}
		} else if at(0).k == kNil {
			r = no
		}
	case "Empty", "NotEmpty", "Zero", "NotZero":
		taint = deep(0)
		if n, ok := size(at(0)); ok && !strings.HasSuffix(name, "Zero") {
			r = triOf(n == 0)
		} else if at(0).k == kNil {
			r = yes
		} else if at(0).k == kConst {
			r = equal(at(0), zero(orNil(at(0).t)), false, 3)
		}
		if strings.HasPrefix(name, "Not") {
			r = flip(r)
		}
	case "Len":
		taint = at(0).taint || at(1).taint
		if m, ok := at(0).ref.(*mapV); ok {
			taint = taint || m.c.v.taint
		}
		n, ok1 := size(at(0))
		w, ok2 := at(1).asInt()
		if ok1 && ok2 {
			r = triOf(n == w)
		}
	case "Contains", "NotContains":
		taint = deep(0) || deep(1)
		if s, ok := at(0).asStr(); ok {
			if w, ok := at(1).asStr(); ok {
				r = triOf(strings.Contains(s, w))
			}
		}
		if name == "NotContains" {
			r = flip(r)
		}
	case "Greater", "GreaterOrEqual", "Less", "LessOrEqual":
		op := map[string]tokenT{"Greater": tokGTR, "GreaterOrEqual": tokGEQ, "Less": tokLSS, "LessOrEqual": tokLEQ}[name]
		v := in.binop(op, at(0), at(1), types.Typ[types.Bool])
		r, taint = b(v), v.taint
	default:
		// An assertion this producer does not read: it may observe anything.
		for _, a := range args {
			taint = taint || deepTaint(a)
			in.escape(a)
		}
	}
	switch {
	case r == no:
		in.fail(stop)
	case r == maybe && taint:
		in.mayFail = true
	}
	if name == "NoError" || name == "Nil" || name == "Error" || name == "NotNil" {
		in.assumed(name, args)
	}
	if t == nil {
		return in.none()
	}
	if tup, ok := t.(*types.Tuple); ok && tup.Len() == 0 {
		return in.none()
	}
	return triVal(r, taint)
}

// higher models library calls that take a function or an ordering, and the
// regular-expression calls whose results are plain data.
func (in *interp) higher(name string, recv *val, args []val, t types.Type) (val, bool) {
	if recv != nil && recv.k == kHost {
		re, ok := recv.ref.(*regexp.Regexp)
		if !ok {
			return val{}, false
		}
		m := reflect.ValueOf(re).MethodByName(name[strings.LastIndex(name, ".")+1:])
		if !m.IsValid() {
			return val{}, false
		}
		v, ok := callNative(m.Interface(), args, t)
		return v.withT(recv.taint), ok
	}
	str := func(i int) ([]rune, bool) {
		if i >= len(args) {
			return nil, false
		}
		s, ok := args[i].asStr()
		return []rune(s), ok && len(s) < 1<<12 && utf8.ValidString(s)
	}
	switch name {
	case "regexp.MustCompile", "regexp.Compile":
		s, ok := args[0].asStr()
		if !ok {
			return val{}, false
		}
		re, err := regexp.Compile(s)
		if err != nil {
			return val{}, false
		}
		v := val{k: kHost, t: t, ref: re, taint: args[0].taint}
		if name == "regexp.Compile" {
			v.t = t.(*types.Tuple).At(0).Type()
			return tuple([]val{v, {k: kNil}}), true
		}
		return v, true
	case "strings.IndexFunc", "strings.ContainsFunc", "strings.FieldsFunc", "strings.TrimFunc", "strings.TrimLeftFunc", "strings.TrimRightFunc", "strings.Map":
		si, fi := 0, 1
		if name == "strings.Map" {
			si, fi = 1, 0
		}
		rs, ok := str(si)
		if !ok {
			return val{}, false
		}
		taint := args[si].taint
		table := map[rune]rune{}
		for _, r := range rs {
			if _, done := table[r]; done {
				continue
			}
			v, ok := in.callFunc(args[fi], constV(constant.MakeInt64(int64(r)), types.Typ[types.Rune]).withT(taint))
			if !ok || v.k != kConst {
				return val{}, false
			}
			taint = taint || v.taint
			if b, ok := v.asBool(); ok {
				table[r] = 0
				if b {
					table[r] = 1
				}
			} else if n, ok := v.asInt(); ok {
				table[r] = rune(n)
			}
		}
		is := func(r rune) bool { return table[r] == 1 }
		s := string(rs)
		var out any
		switch name {
		case "strings.IndexFunc":
			out = strings.IndexFunc(s, is)
		case "strings.ContainsFunc":
			out = strings.ContainsFunc(s, is)
		case "strings.FieldsFunc":
			out = strings.FieldsFunc(s, is)
		case "strings.TrimFunc":
			out = strings.TrimFunc(s, is)
		case "strings.TrimLeftFunc":
			out = strings.TrimLeftFunc(s, is)
		case "strings.TrimRightFunc":
			out = strings.TrimRightFunc(s, is)
		default:
			out = strings.Map(func(r rune) rune { return table[r] }, s)
		}
		return fromNative(reflect.ValueOf(out), t).withT(taint), true
	case "sort.Slice", "sort.SliceStable", "slices.SortFunc", "slices.SortStableFunc":
		s, ok := args[0].ref.(*sliceV)
		if !ok || s.len > 64 {
			return val{}, false
		}
		// Only an ordering that decides every pair is modelled: an unstable
		// sort may otherwise return ties in any order.
		taint := args[0].taint
		less := func(i, j int) (bool, bool) {
			var v val
			var ok bool
			if strings.HasPrefix(name, "sort.") {
				v, ok = in.callFunc(args[1], intV(int64(i)), intV(int64(j)))
			} else {
				v, ok = in.callFunc(args[1], s.a[s.off+i].v, s.a[s.off+j].v)
			}
			taint = taint || v.taint
			if b, isB := v.asBool(); isB {
				return b, ok
			}
			n, isN := v.asInt()
			return n < 0, ok && isN
		}
		vals := make([]val, s.len)
		rank := make([]int, s.len)
		for i := range vals {
			vals[i] = s.a[s.off+i].v
			for j := 0; j < s.len; j++ {
				if i == j {
					continue
				}
				a, ok1 := less(j, i)
				b, ok2 := less(i, j)
				if !ok1 || !ok2 || a == b && !strings.Contains(name, "Stable") {
					return val{}, false
				}
				if a || a == b && j < i {
					rank[i]++
				}
			}
		}
		used := map[int]bool{}
		for _, r := range rank {
			used[r] = true
		}
		if len(used) != s.len {
			return val{}, false
		}
		for i, v := range vals {
			in.set(s.a[s.off+rank[i]], v.withT(taint))
		}
		return in.none(), true
	}
	return val{}, false
}

// sortPlain sorts a slice of known strings or numbers.
func (in *interp) sortPlain(v val) (val, bool) {
	if v.k == kNil {
		return in.none(), true
	}
	if s, ok := v.ref.(*sliceV); ok {
		vs := make([]val, s.len)
		for i := range vs {
			vs[i] = s.a[s.off+i].v
			if vs[i].k != kConst || vs[i].c.Kind() == constant.Bool {
				return val{}, false
			}
		}
		slices.SortStableFunc(vs, func(a, b val) int {
			if constant.Compare(a.c, tokLSS, b.c) {
				return -1
			}
			if constant.Compare(b.c, tokLSS, a.c) {
				return 1
			}
			return 0
		})
		for i := range vs {
			in.set(s.a[s.off+i], vs[i])
		}
		return in.none(), true
	}
	return val{}, false
}
