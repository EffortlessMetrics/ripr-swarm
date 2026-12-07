<!-- section: Fixed -->
- A changed field whose new value is a nested record literal (`inner: Inner { x: dx, lift: 1 }`) no longer reads `exposed` for a test that reads only an unchanged part of it (`p.inner.x`); a read of the changed sub-field or of the field whole still confirms (#17154).
