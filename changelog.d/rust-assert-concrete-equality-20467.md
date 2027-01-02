<!-- section: Fixed -->

- Lone `assert!(lhs == concrete)` still classifies as a weak relational check at extract time; when predicate flow and owner-return admission allow, ripr now grades it like the matching `assert_eq!` twin for strong exposure credit, without promoting unread changed conditions (#20467, #21451).