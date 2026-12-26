# CommonJS class export bound to a different declaration

Spec: RIPR-SPEC-0243

## Given

The module declares two classes and exports `Other` as `Cart`.
The Jest test constructs the named export and asserts its return value at 50.

## When

The edited declaration, `Cart.total`, includes 50 in the discount.

## Then

The named export constructs Other. Its method returns 45 on both versions. The changed Cart.total reads no_static_path.

```expected-classes
probe:shop_src_cart.js:typescript_preview:f1c538a8 -> no_static_path
```

## Must Not

Crediting the same-named declaration would assign the test to the wrong method.
