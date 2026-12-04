use std::f64::consts::FRAC_1_SQRT_2;

use crate::domain::error::QviError;

const FRAC_1_SQRT_PI: f64 = 0.5641895835477563;
const FRAC_1_SQRT_2PI: f64 = 0.3989422804014327;

fn split_exp_factor(y: f64) -> f64 {
    let ysq = (y * 16.0).trunc() / 16.0;
    let del = (y - ysq) * (y + ysq);
    (-ysq * ysq).exp() * (-del).exp()
}

/// Computes `erfc(y)` for `y >= 0.0` using Cody's rational Chebyshev approximation (TOMS 715).
fn cody_erfc_nonneg(y: f64) -> f64 {
    if y <= 0.46875 {
        let z = y * y;
        let num = (1.8577770618460315e-01 * z + 3.1611237438705656e00) * z + 1.1386415415105016e02;
        let num = (num * z + 3.77485237685302e2) * z + 3.2093775891384695e03;
        let den = (z + 2.3601290952344121e01) * z + 2.4402463793444417e02;
        let den = (den * z + 1.2826165260773723e03) * z + 2.844236833439171e3;
        return 1.0 - y * num / den;
    }
    if y <= 4.0 {
        let num = (2.1531153547440385e-08 * y + 5.641884969886701e-1) * y + 8.883149794388375e0;
        let num = (num * y + 6.611919063714163e1) * y + 2.986351381974001e2;
        let num = (num * y + 8.81952221241769e2) * y + 1.7120476126340706e03;
        let num = (num * y + 2.0510783778260715e03) * y + 1.2303393547979973e03;
        let den = (y + 1.5744926110709835e01) * y + 1.176939508913125e2;
        let den = (den * y + 5.371811018620099e2) * y + 1.6213895745666902e03;
        let den = (den * y + 3.2907992357334596e03) * y + 4.362619090143247e3;
        let den = (den * y + 3.4393676741437216e03) * y + 1.2303393548037494e03;
        return split_exp_factor(y) * (num / den);
    }
    if y >= 26.6 {
        return 0.0;
    }
    let z = 1.0 / (y * y);
    let num = (1.6315387137302098e-02 * z + 3.0532663496123234e-01) * z + 3.6034489994980444e-01;
    let num = (num * z + 1.2578172611122925e-01) * z + 1.608378514874228e-2;
    let num = num * z + 6.587491615298378e-4;
    let den = (z + 2.568520192289822e0) * z + 1.8729528499234605e00;
    let den = (den * z + 5.279051029514285e-1) * z + 6.051834131244132e-2;
    let den = den * z + 2.3352049762686919e-03;
    split_exp_factor(y) * ((FRAC_1_SQRT_PI - z * num / den) / y)
}

/// Standard normal cumulative distribution function `Phi(x)` with `< 1e-14` relative tail precision.
pub fn normal_cdf(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x == f64::INFINITY {
        return 1.0;
    }
    if x == f64::NEG_INFINITY {
        return 0.0;
    }
    let y = x.abs() * FRAC_1_SQRT_2;
    if x >= 0.0 {
        1.0 - 0.5 * cody_erfc_nonneg(y)
    } else {
        0.5 * cody_erfc_nonneg(y)
    }
}

fn acklam_tail(tail_p: f64) -> f64 {
    let q = (-2.0 * tail_p.ln()).sqrt();
    let num = (-7.784894002430293e-03 * q - 3.223964580411365e-01) * q - 2.400758277161838e00;
    let num =
        ((num * q - 2.549732539343734e00) * q + 4.374664141464968e00) * q + 2.938163982698783e00;
    let den = (7.784695709041462e-03 * q + 3.224671290700398e-01) * q + 2.445134137142996e00;
    let den = (den * q + 3.754408661907416e00) * q + 1.0;
    num / den
}

/// Inverse standard normal CDF via Peter Acklam's approximation and one Halley refinement step.
pub fn normal_inv_cdf(p: f64) -> Result<f64, QviError> {
    if !p.is_finite() || p <= 0.0 || p >= 1.0 {
        return Err(QviError::InvalidProbability(p));
    }
    let p_low = 0.02425;
    let mut x = if p < p_low {
        acklam_tail(p)
    } else if p <= 1.0 - p_low {
        let q = p - 0.5;
        let r = q * q;
        let num = (-3.969683028665376e01 * r + 2.209460984245205e02) * r - 2.759285104469687e02;
        let num =
            ((num * r + 1.38357751867269e2) * r - 3.066479806614716e01) * r + 2.506628277459239e00;
        let den = (-5.447609879822406e01 * r + 1.615858368580409e02) * r - 1.556989798598866e02;
        let den = ((den * r + 6.680131188771972e01) * r - 1.328068155288572e01) * r + 1.0;
        num * q / den
    } else {
        -acklam_tail(1.0 - p)
    };
    let err = if p <= 0.5 {
        normal_cdf(x) - p
    } else {
        (1.0 - p) - normal_cdf(-x)
    };
    let pdf = (-0.5 * x * x).exp() * FRAC_1_SQRT_2PI;
    if pdf > 0.0 && err.is_finite() {
        let u = err / pdf;
        let denom = 1.0 + 0.5 * x * u;
        if u.is_finite() && denom.abs() > 1e-12 {
            x -= u / denom;
        }
    }
    Ok(x)
}
