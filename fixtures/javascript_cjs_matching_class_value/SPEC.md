# CommonJS class export bound to a matching declaration

Spec: RIPR-SPEC-0243

## Given

The module declares two classes and exports `Cart` as `Cart`.
The Jest test constructs the named export and asserts its return value at 50.

## When

The edited declaration, `Cart.total`, includes 50 in the discount.

## Then

The named export constructs the changed declaration. The boundary assertion reads exposed.

```expected-classes
probe:shop_src_cart.js:typescript_preview:f1c538a8 -> exposed
```

## Must Not

Dropping the constructor relation would hide a discriminating assertion.
