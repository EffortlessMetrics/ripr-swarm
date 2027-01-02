<!-- section: Fixed -->

Rust field-construction credit no longer treats a direct `assert_eq!(owner(..).field, literal)` as a discriminator when the closed field reader shows the literal cannot match the owner for that call (#22063, RIPR-SPEC-0225).