// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! UUID values: 16 bytes, ordered by those bytes (§3.1).
//!
//! A UUID is usually seen as 36 characters of text, but it is really a
//! 128-bit number, and Rocoto keeps it as its 16 bytes: less than half
//! the space, and quicker to compare. The text form is only for showing:
//!
//! ```text
//!   bytes  12 3e 45 67 e8 9b 12 d3 a4 56 42 66 14 17 40 00
//!   text   123e4567-e89b-12d3-a456-426614174000
//!          └ 4 ──┘ └2─┘ └2─┘ └2─┘ └── 6 bytes ─┘
//! ```
//!
//! Ordering by bytes is also ordering by the text, since each byte is two
//! hex digits, most significant first. UUIDs of version 7, which start
//! with a timestamp, then sort by when they were made.

use std::fmt;

/// A `uuid` value.
///
/// ```
/// use rocoto_ir::values::Uuid;
///
/// let id = Uuid::from_bytes([
///     0x12, 0x3e, 0x45, 0x67, 0xe8, 0x9b, 0x12, 0xd3,
///     0xa4, 0x56, 0x42, 0x66, 0x14, 0x17, 0x40, 0x00,
/// ]);
/// assert_eq!(id.to_string(), "123e4567-e89b-12d3-a456-426614174000");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Uuid([u8; 16]);

impl Uuid {
    /// The UUID with these bytes, most significant first.
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Uuid(bytes)
    }

    /// Its bytes, most significant first.
    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

/// Prints the usual lowercase, hyphenated form.
impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, byte) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                f.write_str("-")?;
            }
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_the_nil_and_max_uuids() {
        let nil = Uuid::from_bytes([0; 16]);
        let max = Uuid::from_bytes([0xff; 16]);
        assert_eq!(nil.to_string(), "00000000-0000-0000-0000-000000000000");
        assert_eq!(max.to_string(), "ffffffff-ffff-ffff-ffff-ffffffffffff");
        assert_eq!(max.as_bytes(), &[0xff; 16]);
    }

    #[test]
    fn orders_by_the_first_byte_that_differs() {
        let mut a = [0; 16];
        let mut b = [0; 16];
        a[15] = 0xff;
        b[0] = 0x01;
        assert!(Uuid::from_bytes(a) < Uuid::from_bytes(b));
    }
}
