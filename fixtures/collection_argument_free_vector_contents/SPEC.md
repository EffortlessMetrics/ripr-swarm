# Fixture: collection_argument_free_vector_contents

Spec: RIPR-SPEC-0351

## Given

A free function pushes two integers into a vector passed by mutable reference.
The parameter and the caller's local have different names.

## When

The second push uses the neutral expression `x * 1`. Runtime controls delete
the push or change the value to `x + 1`.

## Then

Both findings read `exposed` and the exact comparison fails for both mutations because it reads the vector passed to the owner.

## Must Not

- Count an unexecuted test as evidence.
- Credit a comparison on a replacement vector.
