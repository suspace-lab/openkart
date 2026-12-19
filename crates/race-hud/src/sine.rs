// Exact P3528/GF3229 proven SSE tables from engine/src/math/native-sine-data.ts.
// Integer bits preserve both polynomial lanes without decimal conversion.
const C: [u64; 14] = [
    0xbfc5555555555555,
    0xbfe0000000000000,
    0x3f81111111111111,
    0x3fa5555555555555,
    0xbf2a01a01a01a01a,
    0xbf56c16c16c16c17,
    0x3ec71de3a556c734,
    0x3efa01a01a01a01a,
    0x40245f306dc9c883,
    0x4338000000000000,
    0x3d90b4611a600000,
    0x3d90b4611a600000,
    0x3fb921fb54400000,
    0x3b63198a2e037073,
];
const Q: [u64; 256] = [
    0x0,
    0x0,
    0x0,
    0x3ff0000000000000,
    0xbf73b92e176d6d31,
    0x3fb917a6bc29b42c,
    0xbc3e2718e0000000,
    0x3ff0000000000000,
    0xbf93ad06011469fb,
    0x3fc8f8b83c69a60b,
    0xbc626d19c0000000,
    0x3ff0000000000000,
    0xbfa60bea939d225a,
    0x3fd294062ed59f06,
    0xbc75d28da0000000,
    0x3ff0000000000000,
    0xbfb37ca1866b95cf,
    0x3fd87de2a6aea963,
    0xbc672cede0000000,
    0x3ff0000000000000,
    0xbfbe3a6873fa1279,
    0x3fde2b5d3806f63b,
    0x3c5e0d8920000000,
    0x3ff0000000000000,
    0xbfc592675bc57974,
    0x3fe1c73b39ae68c8,
    0x3c8b25dd20000000,
    0x3ff0000000000000,
    0xbfcd0dfe53aba2fd,
    0x3fe44cf325091dd6,
    0x3c68076a20000000,
    0x3ff0000000000000,
    0x3fca827999fcef32,
    0x3fe6a09e667f3bcd,
    0xbc8bdd3420000000,
    0x3fe0000000000000,
    0x3fc133cc94247758,
    0x3fe8bc806b151741,
    0xbc82c5e120000000,
    0x3fe0000000000000,
    0x3fac73b39ae68c87,
    0x3fea9b66290ea1a3,
    0x3c39f630e0000000,
    0x3fe0000000000000,
    0xbf9d4a2c7f909c4e,
    0x3fec38b2f180bdb1,
    0xbc76e0b180000000,
    0x3fe0000000000000,
    0xbfbe087565455a75,
    0x3fed906bcf328d46,
    0x3c7457e620000000,
    0x3fe0000000000000,
    0x3fa4a03176acf82d,
    0x3fee9f4156c62dda,
    0x3c8760b1e0000000,
    0x3fd0000000000000,
    0xbfac1d1f0e5967d5,
    0x3fef6297cff75cb0,
    0x3c75621720000000,
    0x3fd0000000000000,
    0xbf9ba1650f592f50,
    0x3fefd88da3d12526,
    0xbc887df640000000,
    0x3fc0000000000000,
    0x0,
    0x3ff0000000000000,
    0x0,
    0x0,
    0x3f9ba1650f592f50,
    0x3fefd88da3d12526,
    0xbc887df640000000,
    0xbfc0000000000000,
    0x3fac1d1f0e5967d5,
    0x3fef6297cff75cb0,
    0x3c75621720000000,
    0xbfd0000000000000,
    0xbfa4a03176acf82d,
    0x3fee9f4156c62dda,
    0x3c8760b1e0000000,
    0xbfd0000000000000,
    0x3fbe087565455a75,
    0x3fed906bcf328d46,
    0x3c7457e620000000,
    0xbfe0000000000000,
    0x3f9d4a2c7f909c4e,
    0x3fec38b2f180bdb1,
    0xbc76e0b180000000,
    0xbfe0000000000000,
    0xbfac73b39ae68c87,
    0x3fea9b66290ea1a3,
    0x3c39f630e0000000,
    0xbfe0000000000000,
    0xbfc133cc94247758,
    0x3fe8bc806b151741,
    0xbc82c5e120000000,
    0xbfe0000000000000,
    0xbfca827999fcef32,
    0x3fe6a09e667f3bcd,
    0xbc8bdd3420000000,
    0xbfe0000000000000,
    0x3fcd0dfe53aba2fd,
    0x3fe44cf325091dd6,
    0x3c68076a20000000,
    0xbff0000000000000,
    0x3fc592675bc57974,
    0x3fe1c73b39ae68c8,
    0x3c8b25dd20000000,
    0xbff0000000000000,
    0x3fbe3a6873fa1279,
    0x3fde2b5d3806f63b,
    0x3c5e0d8920000000,
    0xbff0000000000000,
    0x3fb37ca1866b95cf,
    0x3fd87de2a6aea963,
    0xbc672cede0000000,
    0xbff0000000000000,
    0x3fa60bea939d225a,
    0x3fd294062ed59f06,
    0xbc75d28da0000000,
    0xbff0000000000000,
    0x3f93ad06011469fb,
    0x3fc8f8b83c69a60b,
    0xbc626d19c0000000,
    0xbff0000000000000,
    0x3f73b92e176d6d31,
    0x3fb917a6bc29b42c,
    0xbc3e2718e0000000,
    0xbff0000000000000,
    0x0,
    0x0,
    0x0,
    0xbff0000000000000,
    0x3f73b92e176d6d31,
    0xbfb917a6bc29b42c,
    0x3c3e2718e0000000,
    0xbff0000000000000,
    0x3f93ad06011469fb,
    0xbfc8f8b83c69a60b,
    0x3c626d19c0000000,
    0xbff0000000000000,
    0x3fa60bea939d225a,
    0xbfd294062ed59f06,
    0x3c75d28da0000000,
    0xbff0000000000000,
    0x3fb37ca1866b95cf,
    0xbfd87de2a6aea963,
    0x3c672cede0000000,
    0xbff0000000000000,
    0x3fbe3a6873fa1279,
    0xbfde2b5d3806f63b,
    0xbc5e0d8920000000,
    0xbff0000000000000,
    0x3fc592675bc57974,
    0xbfe1c73b39ae68c8,
    0xbc8b25dd20000000,
    0xbff0000000000000,
    0x3fcd0dfe53aba2fd,
    0xbfe44cf325091dd6,
    0xbc68076a20000000,
    0xbff0000000000000,
    0xbfca827999fcef32,
    0xbfe6a09e667f3bcd,
    0x3c8bdd3420000000,
    0xbfe0000000000000,
    0xbfc133cc94247758,
    0xbfe8bc806b151741,
    0x3c82c5e120000000,
    0xbfe0000000000000,
    0xbfac73b39ae68c87,
    0xbfea9b66290ea1a3,
    0xbc39f630e0000000,
    0xbfe0000000000000,
    0x3f9d4a2c7f909c4e,
    0xbfec38b2f180bdb1,
    0x3c76e0b180000000,
    0xbfe0000000000000,
    0x3fbe087565455a75,
    0xbfed906bcf328d46,
    0xbc7457e620000000,
    0xbfe0000000000000,
    0xbfa4a03176acf82d,
    0xbfee9f4156c62dda,
    0xbc8760b1e0000000,
    0xbfd0000000000000,
    0x3fac1d1f0e5967d5,
    0xbfef6297cff75cb0,
    0xbc75621720000000,
    0xbfd0000000000000,
    0x3f9ba1650f592f50,
    0xbfefd88da3d12526,
    0x3c887df640000000,
    0xbfc0000000000000,
    0x0,
    0xbff0000000000000,
    0x0,
    0x0,
    0xbf9ba1650f592f50,
    0xbfefd88da3d12526,
    0x3c887df640000000,
    0x3fc0000000000000,
    0xbfac1d1f0e5967d5,
    0xbfef6297cff75cb0,
    0xbc75621720000000,
    0x3fd0000000000000,
    0x3fa4a03176acf82d,
    0xbfee9f4156c62dda,
    0xbc8760b1e0000000,
    0x3fd0000000000000,
    0xbfbe087565455a75,
    0xbfed906bcf328d46,
    0xbc7457e620000000,
    0x3fe0000000000000,
    0xbf9d4a2c7f909c4e,
    0xbfec38b2f180bdb1,
    0x3c76e0b180000000,
    0x3fe0000000000000,
    0x3fac73b39ae68c87,
    0xbfea9b66290ea1a3,
    0xbc39f630e0000000,
    0x3fe0000000000000,
    0x3fc133cc94247758,
    0xbfe8bc806b151741,
    0x3c82c5e120000000,
    0x3fe0000000000000,
    0x3fca827999fcef32,
    0xbfe6a09e667f3bcd,
    0x3c8bdd3420000000,
    0x3fe0000000000000,
    0xbfcd0dfe53aba2fd,
    0xbfe44cf325091dd6,
    0xbc68076a20000000,
    0x3ff0000000000000,
    0xbfc592675bc57974,
    0xbfe1c73b39ae68c8,
    0xbc8b25dd20000000,
    0x3ff0000000000000,
    0xbfbe3a6873fa1279,
    0xbfde2b5d3806f63b,
    0xbc5e0d8920000000,
    0x3ff0000000000000,
    0xbfb37ca1866b95cf,
    0xbfd87de2a6aea963,
    0x3c672cede0000000,
    0x3ff0000000000000,
    0xbfa60bea939d225a,
    0xbfd294062ed59f06,
    0x3c75d28da0000000,
    0x3ff0000000000000,
    0xbf93ad06011469fb,
    0xbfc8f8b83c69a60b,
    0x3c626d19c0000000,
    0x3ff0000000000000,
    0xbf73b92e176d6d31,
    0xbfb917a6bc29b42c,
    0x3c3e2718e0000000,
    0x3ff0000000000000,
];

fn coefficient(offset: usize) -> f64 {
    f64::from_bits(C[offset / 8])
}
pub fn native_sine(value: f64) -> Result<f64, &'static str> {
    let exponent = (value.to_bits() >> 48) & 32767;
    if value == 0. && value.is_sign_positive() {
        return Ok(value * 0.9999999999999999);
    }
    if !value.is_finite() || value < 0. || exponent < 0x3030 || exponent > 0x40f5 {
        return Err("P3528 native sin input is outside the proven non-negative normal SSE branch.");
    }
    let scaled = coefficient(64) * value;
    let floor = scaled.floor();
    let fraction = scaled - floor;
    let rounded_i = if fraction < 0.5 {
        floor
    } else if fraction > 0.5 {
        floor + 1.
    } else {
        floor + (floor as i64 & 1) as f64
    };
    if !(-2147483648. ..=2147483647.).contains(&rounded_i) {
        return Err("P3528 cvtsd2si overflow.");
    }
    let quadrant = (rounded_i as i32 & 63) as usize;
    let rounded = scaled + coefficient(72) - coefficient(72);
    let reduction_high = coefficient(96) * rounded;
    let reduction_low = coefficient(80) * rounded;
    let reduced_high = value - reduction_high;
    let reduced = reduced_high - reduction_low;
    let reduction_error = reduced_high - reduced - reduction_low;
    let offset = quadrant * 4;
    let cosine_high = f64::from_bits(Q[offset]);
    let sine_high = f64::from_bits(Q[offset + 1]);
    let sine_low = f64::from_bits(Q[offset + 2]);
    let cosine_low = f64::from_bits(Q[offset + 3]);
    let mut odd_high = coefficient(48) * reduced_high;
    let mut even_high = coefficient(56) * reduced_high;
    let odd_square = reduced * reduced;
    let even_square = reduced * reduced;
    odd_high *= reduced;
    even_high *= reduced;
    let mut odd = coefficient(16) * odd_square;
    let mut even = coefficient(24) * even_square;
    let mut odd_scale = (cosine_high + cosine_low) * reduced;
    let mut even_scale = sine_high;
    odd_scale *= odd_square;
    even_scale *= even_square;
    let odd_fourth = odd_square * odd_square;
    let even_fourth = even_square * even_square;
    odd_high += coefficient(32);
    even_high += coefficient(40);
    odd += coefficient(0);
    even += coefficient(8);
    odd_high *= odd_fourth;
    even_high *= even_fourth;
    odd += odd_high;
    even += even_high;
    odd *= odd_scale;
    even *= even_scale;
    let derivative = sine_high * reduced - (cosine_high + cosine_low);
    let mut correction = rounded * coefficient(104) - reduction_error;
    correction *= derivative;
    correction += sine_low;
    let low_product = cosine_low * reduced;
    let main = cosine_high * reduced + (low_product + sine_high);
    correction += sine_high - (low_product + sine_high) + low_product;
    correction += low_product + sine_high - main + cosine_high * reduced;
    correction += odd;
    correction += even;
    Ok(main + correction)
}
// PARITY-LOCK(process-wave-sine): preserve the independently proven SSE branch
// and original out-of-range rejection. Mature libm/SIMD and GF x87 range reduction
// remain nonchosen: large phase rounding differs. Require original boundary and
// CRT 80-bit evidence plus CPU/GPU A/B before changing. Benefit NOT_MEASURED.
