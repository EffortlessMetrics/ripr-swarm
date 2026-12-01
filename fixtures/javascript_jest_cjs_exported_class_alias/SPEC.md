# Fixture: javascript_jest_cjs_exported_class_alias

Spec: RIPR-SPEC-0243

Additional contract: #16493.

## Given

A CommonJS module declares one class, `Cart`, and exports it as `Basket`.
The Jest test destructures that key and checks the result of
`new Basket().total(50)` against 45.

## When

Analyze the edit from `n > 50` to `n >= 50` in `Cart.total`.

## Then

The finding for `Cart.total` is `exposed` and names one related test. At 50
the original method returns 50 and the edited method returns 45.

```expected-classes
probe:shop_src_cart.js:typescript_preview:f1c538a8 -> exposed
```

## Must Not

- Credit a missing export key or a different receiver for this call.
- Generalize this preview case to dynamic CommonJS exports or arbitrary Jest callbacks.
