package main

// Built-in functions, the standard-library calls whose results the evaluator
// can compute, and what each assertion actually observes.

import (
	"bytes"
	"errors"
	"fmt"
	"go/ast"
	"go/constant"
	"go/token"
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
				if r.spare {
					return unknown(t).withT(v.taint)
				}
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
			if arg(1).k == kConst && n < 0 || ok && c < n {
				panic(unwind{cPanic})
			}
			if !ok || c > 1<<13 {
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
				tmp[i] = copyVal(sr.a[sr.off+i].v)
			}
			for i := range tmp {
				in.put(dr.a[dr.off+i], tmp[i].withT(s.taint))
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
		if in.depth != in.recDepth {
			return val{k: kNil} // only the deferred function itself can recover
		}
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
	case "close":
		in.effect("close")
		if in.tctl > 0 || deepTaint(arg(0)) {
			in.leak = true
		}
	case "print", "println":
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
	var end *cell
	if s.spare && s.len > 0 {
		end = s.a[s.off+s.len-1]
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
			in.put(s.a[s.off+s.len+i], in.convert(a, el.Elem()))
		}
		return val{k: kSlice, t: t, taint: taint, ref: &sliceV{a: s.a, off: s.off, len: s.len + len(add), cap: s.cap, spare: s.spare}}
	}
	n := &sliceV{spare: true}
	for i := 0; i < s.len; i++ {
		c := &cell{copyVal(s.a[s.off+i].v)}
		n.a = append(n.a, c)
		if s.spare { // it may as well be the same memory
			in.older[c], in.newer[s.a[s.off+i]] = s.a[s.off+i], c
		}
	}
	for _, a := range add {
		n.a = append(n.a, &cell{copyVal(in.convert(a, el.Elem()))})
	}
	n.len, n.cap = len(n.a), len(n.a)
	if end != nil {
		// Both results of growing one slice twice may use the same memory.
		if c := in.twice[end]; c != nil {
			in.set(c, unknown(c.v.t).withT(deepTaint(c.v) || taint))
		}
		in.twice[end] = n.a[s.len]
	}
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
		if f := r.Float(); math.IsNaN(f) || math.IsInf(f, 0) || f == 0 && math.Signbit(f) {
			return unknown(t)
		}
		return fit(constant.MakeFloat64(r.Float()), t)
	case reflect.Slice:
		if r.IsNil() {
			return val{k: kNil, t: t}
		}
		s := &sliceV{len: r.Len(), cap: r.Len(), spare: true}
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

// fmtArg stands for a value with an Error or String method, whose text only
// some verbs print.
type fmtArg struct {
	text  string
	under any // what the other verbs print, or nil when that is not known
	bad   *bool
}

func (a *fmtArg) Error() string { return a.text }

func (a *fmtArg) Format(s fmt.State, verb rune) {
	x := a.under
	if strings.ContainsRune("vsxXq", verb) {
		x = a.text
	}
	if x == nil || s.Flag('#') {
		*a.bad = true
		return
	}
	fmt.Fprintf(s, fmt.FormatString(s, verb), x)
}

// plainArg gives fmt a number, string or boolean the way the program would.
func plainArg(v val) (any, bool) {
	switch v.c.Kind() {
	case constant.String:
		return constant.StringVal(v.c), true
	case constant.Bool:
		return constant.BoolVal(v.c), true
	case constant.Int:
		if b, ok := orNil(v.t).Underlying().(*types.Basic); !ok || b.Info()&types.IsInteger != 0 {
			i, ok := constant.Int64Val(v.c)
			return i, ok
		}
	case constant.Float:
	default:
		return nil, false
	}
	f, _ := constant.Float64Val(constant.ToFloat(v.c))
	if b, ok := orNil(v.t).Underlying().(*types.Basic); ok && b.Kind() == types.Float32 {
		return float32(f), true
	}
	return f, true
}

// format renders fmt verbs over values whose text is certain. The second
// result lists the errors that %w wraps.
func (in *interp) format(f string, args val, ln int) (val, []val) {
	var xs []any
	errs := map[error]val{}
	taint := deepTaint(args)
	bad := false
	if s, ok := args.ref.(*sliceV); ok {
		for i := 0; i < s.len; i++ {
			v := s.a[s.off+i].v
			a := &fmtArg{bad: &bad}
			known, isErr := false, false
			switch {
			case v.k == kErr:
				isErr = true
				a.text, known = v.ref.(*errV).msg.asStr()
			default:
				if m, _ := in.method(v, "Format"); m != nil {
					break
				}
				for _, name := range []string{"Error", "String"} {
					m, r := in.method(v, name)
					if m == nil {
						continue
					}
					isErr = name == "Error"
					var txt val
					if in.guard(func() ctl { txt, _ = in.callMethod(m, r, nil); return cNext }) == cNext {
						a.text, known = txt.asStr()
					}
					taint = taint || txt.taint
					if v.k == kConst {
						a.under, _ = plainArg(v)
					}
					break
				}
			}
			switch {
			case known:
				xs = append(xs, a)
			case v.k == kConst && plain(v.t) && !isErr:
				x, ok := plainArg(v)
				bad = bad || !ok
				xs = append(xs, x)
			case v.k == kNil && v.t == nil:
				xs = append(xs, nil)
			default:
				if v.k != kErr {
					in.lostText(v)
				}
				if v.k != kErr && v.k != kNil && v.t != nil {
					isErr = types.Implements(v.t, types.Universe.Lookup("error").Type().Underlying().(*types.Interface))
				}
				bad = true
				xs = append(xs, a)
			}
			if isErr {
				errs[a] = v
			}
		}
	} else if args.k != kNil {
		bad = true
	}
	var wraps []val
	if strings.Contains(f, "%T") || strings.Contains(f, "%#") || strings.Contains(f, "%p") {
		in.lostText(args)
		bad = true
	}
	if ln == 3 {
		err := fmt.Errorf(f, xs...)
		ws := []error{errors.Unwrap(err)}
		if m, ok := err.(interface{ Unwrap() []error }); ok {
			ws = m.Unwrap()
		}
		for _, w := range ws {
			if v, ok := errs[w]; ok {
				wraps = append(wraps, v)
			} else if w != nil {
				wraps = append(wraps, unknown(nil))
			}
		}
		f, xs = "%s", []any{err}
	}
	out := ""
	switch ln {
	case 1:
		out = fmt.Sprintln(xs...)
	case 2:
		out = fmt.Sprint(xs...)
	default:
		out = fmt.Sprintf(f, xs...)
	}
	if bad || strings.Contains(out, "%!") {
		// The text of a misused verb names the type of the operand.
		return unknown(types.Typ[types.String]).withT(taint), wraps
	}
	return strV(out).withT(taint), wraps
}

// lostText accounts for the methods that formatting may call on a value and on
// everything inside it.
func (in *interp) lostText(v val) {
	name, held := in.callName, in.escaped
	in.callName, in.escaped = "fmt.", map[*cell]bool{}
	in.spec(func() val { in.escape(v); return v }) // formatting changes nothing
	in.callName, in.escaped = name, held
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
		if n, ok := arg(1).asInt(); ok && n < 0 && name == "strings.Repeat" {
			panic(unwind{cPanic})
		}
		if fn := natives[name]; fn != nil {
			if v, ok := callNative(fn, args, t); ok {
				if s, ok := arg(0).ref.(*sliceV); ok && (name == "bytes.TrimSpace" || name == "bytes.TrimPrefix" || name == "bytes.TrimSuffix") {
					if r, ok := v.ref.(*sliceV); ok {
						n := 0
						if name == "bytes.TrimPrefix" {
							n = s.len - r.len
						} else if name == "bytes.TrimSpace" {
							for ; n < s.len-r.len; n++ {
								if b, _ := s.a[s.off+n].v.asInt(); b > 127 || !unicode.IsSpace(rune(b)) {
									break
								}
							}
						}
						v.ref = &sliceV{a: s.a, off: s.off + n, len: r.len, cap: s.cap - n}
					}
				}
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
	before := in.answered
	in.answered = false
	if v, ok := in.stdlib(name, recv, args, t); ok {
		in.answered = in.answered || before
		return v, true
	}
	in.leak = in.leak || in.answered // it stopped on an answer that depends on the change
	in.answered = in.answered || before
	switch name {
	case "errors.New":
		return errOf(arg(0), nil), true
	case "fmt.Errorf":
		s, ok := arg(0).asStr()
		msg, wraps := in.format(s, arg(1), 3)
		if !ok {
			msg = unknown(types.Typ[types.String]).withT(arg(0).taint)
			wraps = []val{unknown(nil)}
		}
		return errOf(msg.withT(arg(0).taint), wraps), true
	case "errors.Is":
		r, taint := in.isErr(arg(0), arg(1))
		return triVal(r, taint), true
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
		if c := in.globals["os::var Stdout"]; c != nil && !in.writeTo(c.v, v) {
			return in.opaque([]val{c.v, v}, false, t, true), true // the test took its place
		} else if c == nil {
			in.set(in.stdout, concat(in.stdout.v, v))
		}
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
		for _, a := range []val{arg(0), arg(1)} {
			if cmpSpecial(a.t, map[types.Type]bool{}) {
				r = maybe
				in.lostDyn["Equal"] = true
			}
		}
		if f.Name() == "Equal" {
			return triVal(r, taint), true
		}
		switch r {
		case yes:
			return strV("").withT(taint), true
		case no:
			return val{k: kUnknown, t: types.Typ[types.String], ref: someText{}, taint: taint}, true
		}
		return unknown(types.Typ[types.String]).withT(taint), true
	case "os.Exit", "log.Fatal", "log.Fatalf", "log.Fatalln", "runtime.Goexit":
		if code, ok := arg(0).asInt(); f.Name() == "Exit" && (!ok || code == 0) {
			in.exits = true
		}
		in.decided = append(in.decided, decided{}) // no check of the test
		in.fail(true, checkUnknown)                // the test binary reports each of these as a failure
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

// cmpSpecial says whether go-cmp does more with a type than compare its
// parts: it calls an Equal method and panics on an unexported field.
func cmpSpecial(t types.Type, seen map[types.Type]bool) bool {
	if t == nil || seen[t] {
		return false
	}
	seen[t] = true
	if m, _, _ := types.LookupFieldOrMethod(t, true, nil, "Equal"); m != nil {
		if _, ok := m.(*types.Func); ok {
			return true
		}
	}
	switch u := t.Underlying().(type) {
	case *types.Interface:
		return true
	case *types.Pointer:
		return cmpSpecial(u.Elem(), seen)
	case *types.Slice:
		return cmpSpecial(u.Elem(), seen)
	case *types.Array:
		return cmpSpecial(u.Elem(), seen)
	case *types.Map:
		return cmpSpecial(u.Elem(), seen)
	case *types.Struct:
		for i := 0; i < u.NumFields(); i++ {
			if !u.Field(i).Exported() || cmpSpecial(u.Field(i).Type(), seen) {
				return true
			}
		}
	}
	return false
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
	if x.len != y.len {
		return no
	}
	r := yes
	for i := 0; i < x.len; i++ {
		r = min(r, equal(x.a[x.off+i].v, y.a[y.off+i].v, false, 6))
	}
	return r
}

// sentinelName gives one name to an error variable that two packages export.
func sentinelName(pkg, name string) string {
	if pkg == "os" && (name == "ErrNotExist" || name == "ErrExist" || name == "ErrPermission" || name == "ErrInvalid" || name == "ErrClosed") {
		pkg = "io/fs"
	}
	if pkg == "path/filepath" && (name == "SkipDir" || name == "SkipAll") {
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
	for sentinel, name := range map[error]string{filepath.ErrBadPattern: "path/filepath.ErrBadPattern", strconv.ErrRange: "strconv.ErrRange", strconv.ErrSyntax: "strconv.ErrSyntax", path.ErrBadPattern: "path.ErrBadPattern"} {
		if err == sentinel {
			e.sentinel = name
		} else if errors.Is(err, sentinel) {
			e.wrap = []val{{k: kErr, t: types.Universe.Lookup("error").Type(), ref: &errV{msg: strV(sentinel.Error()), sentinel: name}}}
		}
	}
	return e
}

func (in *interp) osErr(err val, kind string) (val, bool) {
	taint := deepTaint(err)
	if n := namedOf(orNil(err.t)); n != nil && (pathOf(n) == "io/fs" || pathOf(n) == "os") {
		if inner, ok := wrapped(err); ok {
			err = inner
		}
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

// isErr is errors.Is. When the answer is open, the methods it may have called
// count as called with unknown arguments.
func (in *interp) isErr(err, target val) (tri, bool) {
	before := in.answered
	in.answered = false
	r := in.errIs(err, target, 6)
	taint := in.answered || deepTaint(err) || deepTaint(target)
	in.answered = in.answered || before
	if r == maybe {
		in.lostDyn["Is"], in.lostDyn["Unwrap"] = true, true
	}
	return r, taint
}

// thirdParty says whether an error variable comes from outside the standard
// library, where two names may stand for one error.
func thirdParty(sentinel string) bool {
	first, _, ok := strings.Cut(sentinel, "/")
	return ok && strings.Contains(first, ".")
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
		if thirdParty(err.ref.(*errV).sentinel) {
			r = maybe // it may wrap the target or be another name for it
		}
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
	case "String", "Bytes", "Len", "Grow":
	default:
		// What Bytes gave out earlier shares memory with the buffer.
		for _, b := range s.out {
			for i := 0; i < b.len; i++ {
				in.set(b.a[b.off+i], unknown(b.a[b.off+i].v.t).withT(s.buf.v.taint))
			}
		}
		s.out = nil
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
		b := in.conversion(s.buf.v, t)
		if sl, ok := b.ref.(*sliceV); ok && sl.len > 0 {
			s.out = append(s.out, sl)
			for _, c := range sl.a {
				in.older[c] = s.buf
			}
		}
		return b, true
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
func (in *interp) fail(stop bool, kind checkKind) {
	in.sawFail = true
	if in.maybe == 0 {
		if !in.failed {
			in.failCase = strings.Join(in.kase, "/")
			in.failAt = append(append([]string{}, in.trail...), in.failCase)
		}
		in.failed = true
		if kind == checkUnknown {
			kind = in.failing()
		}
		in.check = max(in.check, kind)
	} else if in.tctl > 0 {
		in.mayFail = true
	}
	if stop {
		panic(unwind{cFail})
	}
}

// checkKind grades what a failing check looks at, weakest first.
type checkKind uint8

const (
	checkUnknown checkKind = iota
	checkErrExists
	checkRelation
	checkErrIdentity
	checkExact
)

func checkName(k checkKind) string {
	return [...]string{"unknown", "error_exists", "relation", "error_identity", "exact_value"}[k]
}

// decided is an if condition that depends on the change and led to the code
// that runs now.
type decided struct {
	x     ast.Expr // nil when the choice was not made by a plain condition
	truth bool
	e     *env
	fr    *frame
}

// failing grades the innermost such condition around a reported failure.
func (in *interp) failing() checkKind {
	if len(in.decided) == 0 {
		return checkUnknown
	}
	d := in.decided[len(in.decided)-1]
	if d.x == nil {
		return checkUnknown
	}
	fr := in.fr
	in.fr = d.fr
	k := in.compares(d.x, d.truth, d.e, 6)
	in.fr = fr
	return k
}

// asserted grades a testify assertion.
func (in *interp) asserted(name string, method bool) checkKind {
	var arg ast.Expr
	if x, i := in.callExpr, 1; x != nil {
		if method {
			i = 0
		}
		if i < len(x.Args) {
			arg = x.Args[i]
		}
	}
	switch name {
	case "Equal", "EqualValues", "Exactly", "JSONEq", "YAMLEq", "EqualError":
		return checkExact
	case "True", "False":
		if arg != nil {
			return in.compares(arg, name == "False", in.callEnv, 6)
		}
	case "NoError", "Error":
		return checkErrExists
	case "Nil", "NotNil":
		if arg != nil && isError(in.typeOf(arg)) {
			return checkErrExists
		}
		if name == "NotNil" {
			return checkRelation
		}
	case "ErrorIs", "NotErrorIs":
		return checkErrIdentity
	case "NotEqual", "NotEqualValues", "ErrorContains", "Empty", "NotEmpty", "NotZero", "Len", "Contains", "NotContains",
		"Greater", "GreaterOrEqual", "Less", "LessOrEqual":
		return checkRelation
	}
	return checkUnknown
}

func isError(t types.Type) bool {
	return t != nil && types.Implements(t, types.Universe.Lookup("error").Type().Underlying().(*types.Interface))
}

// predicates grades library calls that compare their arguments.
var predicates = map[string]checkKind{
	"errors.Is": checkErrIdentity, "errors.As": checkErrIdentity, "os.IsNotExist": checkErrIdentity, "os.IsExist": checkErrIdentity, "os.IsPermission": checkErrIdentity,
	"reflect.DeepEqual": checkExact, "bytes.Equal": checkExact, "slices.Equal": checkExact, "maps.Equal": checkExact, "github.com/google/go-cmp/cmp.Equal": checkExact,
	"strings.Contains": checkRelation, "strings.ContainsAny": checkRelation, "strings.ContainsRune": checkRelation, "strings.HasPrefix": checkRelation, "strings.HasSuffix": checkRelation,
	"strings.EqualFold": checkRelation, "bytes.Contains": checkRelation, "bytes.HasPrefix": checkRelation, "bytes.HasSuffix": checkRelation, "slices.Contains": checkRelation,
	"strings.Index": checkRelation, "strings.LastIndex": checkRelation, "strings.Count": checkRelation, "bytes.Index": checkRelation, "bytes.Count": checkRelation,
}

// compares grades a condition that has the given outcome when the test fails.
func (in *interp) compares(x ast.Expr, truth bool, e *env, depth int) checkKind {
	if depth == 0 {
		return checkUnknown
	}
	switch x := ast.Unparen(x).(type) {
	case *ast.UnaryExpr:
		if x.Op == token.NOT {
			return in.compares(x.X, !truth, e, depth-1)
		}
	case *ast.BinaryExpr:
		switch x.Op {
		case token.LAND, token.LOR:
			l := in.spec(func() val { return in.raw(x.X, e) })
			b, ok := l.asBool()
			if !ok {
				return checkUnknown
			}
			if b == (x.Op == token.LOR) { // the left side alone decided
				return in.compares(x.X, b, e, depth-1)
			}
			r := in.spec(func() val { return in.raw(x.Y, e) })
			if truth == (x.Op == token.LOR) || !l.taint {
				return in.compares(x.Y, truth, e, depth-1)
			}
			if !r.taint {
				return in.compares(x.X, b, e, depth-1)
			}
			if k := in.compares(x.X, b, e, depth-1); k == in.compares(x.Y, truth, e, depth-1) {
				return k
			}
			return checkUnknown
		case token.LSS, token.LEQ, token.GTR, token.GEQ:
			return checkRelation
		case token.EQL, token.NEQ:
			return in.equality(x, (x.Op == token.NEQ) == truth, e, depth)
		}
	case *ast.CallExpr:
		f := calledFunc(in.info(), x)
		if f == nil || f.Pkg() == nil {
			return checkUnknown
		}
		if sig := f.Type().(*types.Signature); sig.Recv() == nil {
			if k, ok := predicates[f.Pkg().Path()+"."+f.Name()]; ok {
				return k
			}
		}
		return in.production(f)
	case *ast.SelectorExpr:
		return checkExact // a boolean field, read as it is
	case *ast.Ident:
		return in.assignedFrom(x, truth, e, depth)
	}
	return checkUnknown
}

// production grades the result of a module function used as a condition: a
// test that branches on it checks its exact value.
func (in *interp) production(f *types.Func) checkKind {
	n := in.g.fns[funcID(f)]
	if f.Pkg() != nil && in.g.p.list[f.Pkg().Path()] != nil && (n == nil || !n.test) {
		return checkExact
	}
	return checkUnknown
}

// equality grades `==` and `!=`. differs says that the test fails because the
// two sides are not equal.
func (in *interp) equality(x *ast.BinaryExpr, differs bool, e *env, depth int) checkKind {
	info := in.info()
	kind := checkExact
	for i, a := range []ast.Expr{x.X, x.Y} {
		a = ast.Unparen(a)
		b := ast.Unparen([]ast.Expr{x.Y, x.X}[i])
		if info.Types[a].IsNil() {
			if isError(in.typeOf(b)) {
				return checkErrExists
			}
			continue
		}
		t := in.typeOf(a)
		if t == nil {
			return checkUnknown
		}
		if isErrorIface(t) && !info.Types[b].IsNil() {
			kind = min(kind, checkErrIdentity)
		}
		if bt, ok := t.Underlying().(*types.Basic); ok && bt.Info()&types.IsBoolean != 0 && info.Types[a].Value == nil {
			// `(err != nil) != tt.wantErr` is still only a check for an error.
			if k := in.compares(a, true, e, depth-1); k != checkUnknown {
				kind = min(kind, k)
			}
			continue
		}
		if c, ok := a.(*ast.CallExpr); ok {
			if id, ok := ast.Unparen(c.Fun).(*ast.Ident); ok {
				if b, ok := info.Uses[id].(*types.Builtin); ok && (b.Name() == "len" || b.Name() == "cap") {
					return checkRelation
				}
			}
			if f := calledFunc(info, c); f != nil && f.Pkg() != nil && f.Type().(*types.Signature).Recv() == nil {
				if k, ok := predicates[f.Pkg().Path()+"."+f.Name()]; ok {
					kind = min(kind, k)
				}
			}
		}
	}
	if t := in.typeOf(x.X); !differs && t != nil && !types.Identical(t.Underlying(), types.Typ[types.Bool]) {
		return min(kind, checkRelation) // any other value passes
	}
	return kind
}

// assignedFrom grades a boolean variable by the one place that sets it.
func (in *interp) assignedFrom(id *ast.Ident, truth bool, e *env, depth int) checkKind {
	info, o := in.info(), in.info().ObjectOf(id)
	if o == nil || in.fr.own == nil || in.fr.own.decl == nil || in.fr.own.decl.Body == nil {
		return checkUnknown
	}
	var from ast.Expr
	sets, whole := 0, false
	ast.Inspect(in.fr.own.decl.Body, func(n ast.Node) bool {
		var lhs, rhs []ast.Expr
		switch n := n.(type) {
		case *ast.AssignStmt:
			lhs, rhs = n.Lhs, n.Rhs
		case *ast.ValueSpec:
			for _, name := range n.Names {
				lhs = append(lhs, name)
			}
			rhs = n.Values
		case *ast.RangeStmt:
			lhs = []ast.Expr{n.Key, n.Value}
		case *ast.UnaryExpr:
			if v, ok := ast.Unparen(n.X).(*ast.Ident); ok && n.Op == token.AND && info.ObjectOf(v) == o {
				sets += 2 // written through a pointer
			}
		}
		for i, l := range lhs {
			if v, ok := l.(*ast.Ident); ok && info.ObjectOf(v) == o {
				sets++
				switch {
				case len(rhs) == len(lhs):
					from, whole = rhs[i], true
				case len(rhs) == 1:
					from, whole = rhs[0], false
				}
			}
		}
		return true
	})
	if sets != 1 || from == nil {
		return checkUnknown
	}
	from = ast.Unparen(from)
	if whole {
		return in.compares(from, truth, e, depth-1)
	}
	switch from := from.(type) {
	case *ast.CallExpr:
		if f := calledFunc(info, from); f != nil {
			return in.production(f)
		}
	case *ast.TypeAssertExpr:
		if isErrorIface(in.typeOf(from.X)) {
			return checkErrIdentity
		}
	}
	return checkUnknown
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
	if recv != nil && (recv.k == kPtr || recv.k == kStruct) {
		// A testing.T the test made itself does not report to `go test`.
		return in.opaque(append(args, *recv), false, t, true), true
	}
	switch f.Name() {
	case "Error", "Errorf", "Fail":
		in.fail(false, checkUnknown)
	case "Fatal", "Fatalf", "FailNow":
		in.fail(true, checkUnknown)
	case "Skip", "Skipf", "SkipNow":
		panic(unwind{cStop})
	case "Parallel":
		if recv != nil && recv.k == kT && recv.ref.(*testV).early {
			in.unsupported("t.Parallel after the start of a subtest")
		}
	case "Log", "Logf", "Helper", "Setenv", "Chdir", "ReportAllocs", "ResetTimer", "StopTimer", "StartTimer":
	case "Cleanup":
		if in.maybe > 0 || recv == nil || recv.k != kT {
			in.loseFunc(args[0])
		} else {
			tv := recv.ref.(*testV)
			tv.clean = append(tv.clean, args[0])
		}
	case "Name":
		if recv != nil && recv.k == kT && recv.ref.(*testV).name != "" {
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
		st, up := &testV{early: true}, &testV{}
		if recv != nil && recv.k == kT {
			up = recv.ref.(*testV)
		}
		if up.name != "" && ok && name != "" && !up.used[name] && strconv.Quote(name) == `"`+name+`"` {
			st.name = up.name + "/" + strings.ReplaceAll(name, " ", "_")
		}
		if up.used == nil {
			up.used = map[string]bool{}
		}
		up.used[name] = true
		run := func() {
			in.kase = append(in.kase, "t.Run "+strconv.Quote(name))
			c := in.guard(func() ctl {
				sub := []val{{k: kT, t: recvType(recv), ref: st}}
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
			if c == cPanic {
				panic(unwind{c})
			}
			in.finish(st)
			in.kase = in.kase[:len(in.kase)-1]
		}
		if in.maybe == 0 && startsParallel(fv) {
			// It waits until its parent is done, deferred calls included.
			st.early = false
			kase := slices.Clone(in.kase)
			up.later = append(up.later, func() { in.kase = kase; run() })
			return unknown(t), true
		}
		run()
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

// startsParallel says whether the first thing a subtest does is t.Parallel().
func startsParallel(f *funcV) bool {
	if f.lit == nil || len(f.lit.Body.List) == 0 {
		return false
	}
	if x, ok := f.lit.Body.List[0].(*ast.ExprStmt); ok {
		if c, ok := x.X.(*ast.CallExpr); ok {
			m := calledFunc(f.u.info, c)
			return m != nil && m.FullName() == "(*testing.T).Parallel"
		}
	}
	return false
}

// finish runs what is left when a test function has returned: its parallel
// subtests, and then its cleanups in reverse order.
func (in *interp) finish(tv *testV) {
	kase := in.kase
	for ; len(tv.later) > 0; tv.later = tv.later[1:] {
		tv.later[0]()
	}
	in.kase = kase
	for len(tv.clean) > 0 {
		f := tv.clean[len(tv.clean)-1]
		tv.clean = tv.clean[:len(tv.clean)-1]
		if _, ok := in.callFunc(f); !ok {
			in.loseFunc(f)
		}
	}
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
		vals := []val{{k: kT, ref: &testV{}}}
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
		if k := args[0].k; k == kPtr || k == kStruct {
			// Another implementation of TestingT: what it does with a failure
			// is its own business.
			taint := false
			for _, a := range args {
				taint = taint || deepTaint(a)
			}
			in.mayFail = in.mayFail || taint
			return in.opaque(args, false, t, true)
		}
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
	case "Fail", "FailNow":
		in.fail(stop || name == "FailNow", checkUnknown)
		return boolV(false)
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
		if name == "Nil" && at(0).k == kUnknown {
			r = maybe // a nil pointer in an interface counts as nil here
		}
	case "NotNil", "Error":
		r, taint = flip(isNil(at(0))), at(0).taint
		if name == "NotNil" && at(0).k == kUnknown {
			r = maybe
		}
	case "ErrorIs":
		r, taint = in.isErr(at(0), at(1))
	case "NotErrorIs":
		r, taint = in.isErr(at(0), at(1))
		r = flip(r)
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
		} else if m, recv := in.method(at(0), "Error"); m != nil {
			txt, _ := in.callMethod(m, recv, nil)
			taint = taint || txt.taint
			s, ok1 := txt.asStr()
			w, ok2 := at(1).asStr()
			if ok1 && ok2 {
				r = triOf(s == w || name == "ErrorContains" && strings.Contains(s, w))
			}
		} else {
			in.lostDyn["Error"] = true
		}
	case "Empty", "NotEmpty", "Zero", "NotZero":
		taint = deep(0)
		if _, isArr := arrayOf(at(0).t); isArr {
			// An array is empty when all its elements are zero.
		} else if n, ok := size(at(0)); ok && !strings.HasSuffix(name, "Zero") {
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
		in.fail(stop, in.asserted(name, recv != nil))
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
		if err != nil && name == "regexp.MustCompile" {
			panic(unwind{cPanic})
		} else if err != nil {
			return tuple([]val{{k: kNil, t: t.(*types.Tuple).At(0).Type()}, {k: kErr, t: types.Universe.Lookup("error").Type(), taint: args[0].taint, ref: nativeErr(err)}}).withT(args[0].taint), true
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
			vals[i] = copyVal(s.a[s.off+i].v)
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
			in.put(s.a[s.off+rank[i]], v.withT(taint))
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
