pub mod traits;
pub use traits::Flags;

#[macro_export]
macro_rules! test_flags {
    ($(#[$outer:meta])* $name:ident) => {
        $(#[$outer])*
        #[derive(Clone, Copy, PartialEq, Eq)]
        struct $name {
            bits: u8,
        }
        $crate::__impl_flags! { $name }
    };
}

#[macro_export]
macro_rules! __impl_flags {
    ($PublicBitFlags:ident) => {
        impl $PublicBitFlags {
            const A: Self = Self { bits: 0b01 };
            const B: Self = Self { bits: 0b10 };
            fn first() -> u8 {
                <$PublicBitFlags as $crate::Flags>::bits(&$PublicBitFlags::A)
            }
        }
        impl $crate::Flags for $PublicBitFlags {
            fn bits(&self) -> u8 {
                self.bits
            }
        }
        impl<'a> From<&'a u8> for $PublicBitFlags {
            fn from(bits: &'a u8) -> Self {
                Self { bits: *bits }
            }
        }
    };
}

#[cfg(test)]
mod tests;
