#![no_std]

use core::panic::PanicInfo;

#[cfg(test)]
extern crate std;

#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

#[inline(always)]
fn lerp_channel(base: u8, tint: u8, amount: u32) -> u8 {
    let a = amount.min(100);
    (((base as u32) * (100 - a) + (tint as u32) * a + 50) / 100) as u8
}

/// Compose a Win32 COLORREF using the selected in-process material.
/// COLORREF is 0x00BBGGRR (red in the least-significant byte).
/// mode: 1 = glass, 2 = acrylic. All work is deterministic and allocation-free.
#[no_mangle]
pub extern "C" fn myexplorer_material_composite(
    base: u32,
    tint: u32,
    amount: u32,
    mode: u32,
    x: i32,
    y: i32,
) -> u32 {
    let mut r = lerp_channel((base & 0xff) as u8, (tint & 0xff) as u8, amount);
    let mut g = lerp_channel(((base >> 8) & 0xff) as u8, ((tint >> 8) & 0xff) as u8, amount);
    let mut b = lerp_channel(((base >> 16) & 0xff) as u8, ((tint >> 16) & 0xff) as u8, amount);

    // A slight deterministic grain differentiates the software acrylic tint;
    // glass preserves the base color more closely.
    let mut h = (x as u32).wrapping_mul(0x9e37_79b9)
        ^ (y as u32).wrapping_mul(0x85eb_ca6b)
        ^ base.rotate_left(7)
        ^ tint.rotate_right(5)
        ^ mode.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    let grain = match mode {
        2 => ((h % 3) as i16) - 1,
        _ => 0,
    };
    if grain != 0 {
        r = (r as i16 + grain).clamp(0, 255) as u8;
        g = (g as i16 + grain).clamp(0, 255) as u8;
        b = (b as i16 + grain).clamp(0, 255) as u8;
    }
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_material_preserves_color() {
        let c = 0x0033_6688;
        assert_eq!(myexplorer_material_composite(c, 0x00ff_ffff, 0, 1, 0, 0), c);
    }

    #[test]
    fn full_tint_uses_tint_color() {
        let tint = 0x0012_3456;
        assert_eq!(myexplorer_material_composite(0x00aa_bbcc, tint, 100, 1, 0, 0), tint);
    }
}
