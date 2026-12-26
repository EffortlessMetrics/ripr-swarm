#![cfg_attr(all(not(feature = "std"), not(test)), no_std)]
#![cfg_attr(docsrs, doc = "Levels.")]

pub fn verbose_default() -> bool {
    false
}
