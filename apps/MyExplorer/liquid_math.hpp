#pragma once

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <cmath>
#include <cstdint>
#include <cstring>

namespace LiquidMath {

constexpr float kPi     = 3.14159265358979323846f;
constexpr float kTwoPi  = 6.28318530717958647692f;
constexpr float kHalfPi = 1.57079632679489661923f;
constexpr float kLn2    = 0.69314718055994530942f;
constexpr float kInvLn2 = 1.44269504088896340736f;

// Fast inverse square root with one Newton-Raphson iteration (max relative error < 0.0017).
inline float fast_inv_sqrt(float x) noexcept {
    if (x <= 1e-20f) return 0.0f;
    uint32_t i = 0;
    std::memcpy(&i, &x, sizeof(i));
    i = 0x5F375A86u - (i >> 1);
    float y = 0.0f;
    std::memcpy(&y, &i, sizeof(y));
    y = y * (1.5f - 0.5f * x * y * y);
    return y;
}

// Fast Pade [3/3] rational approximation for e^(-u) with binary range reduction (u >= 0).
inline float fast_exp_neg(float u) noexcept {
    if (u <= 0.0f) return 1.0f;
    if (u >= 24.0f) return 0.0f;
    float kf = std::floor(u * kInvLn2);
    int k = static_cast<int>(kf);
    float r = u - kf * kLn2; // r in [0, ln(2)]
    float r2 = r * r;
    float r3 = r2 * r;
    float num = 120.0f - 60.0f * r + 12.0f * r2 - r3;
    float den = 120.0f + 60.0f * r + 12.0f * r2 + r3;
    float er = num / den;
    // Scale by 2^(-k) via IEEE-754 exponent field subtraction.
    if (k >= 126) return 0.0f;
    uint32_t scale_bits = static_cast<uint32_t>(127 - k) << 23;
    float scale = 0.0f;
    std::memcpy(&scale, &scale_bits, sizeof(scale));
    return er * scale;
}

// 7th-order Horner polynomial for sin/cos after quadrant reduction into [-pi/2, pi/2].
inline void fast_sin_cos(float x, float& out_sin, float& out_cos) noexcept {
    float q = std::floor(x * (1.0f / kTwoPi) + 0.5f);
    x -= q * kTwoPi; // [-pi, pi]
    float cos_sign = 1.0f;
    if (x > kHalfPi) { x = kPi - x; cos_sign = -1.0f; }
    else if (x < -kHalfPi) { x = -kPi - x; cos_sign = -1.0f; }
    float x2 = x * x;
    out_sin = x * (1.0f + x2 * (-0.16666667f + x2 * (0.0083333338f - x2 * 0.0001984127f)));
    out_cos = cos_sign * (1.0f + x2 * (-0.5f + x2 * (0.041666668f - x2 * 0.0013888889f)));
}

// Exact closed-form analytical solver for the 2nd-order damped harmonic oscillator:
//   x'' + 2 * zeta * omega0 * x' + omega0^2 * (x - target) = 0
// Unconditionally stable for any frame delta dt (60 Hz to 360 Hz).
struct LiquidSpring {
    float value = 0.0f;
    float velocity = 0.0f;
    float target = 0.0f;
    float omega0 = 24.0f; // Natural angular frequency (rad/s)
    float zeta = 0.82f;   // Damping ratio (<1 under-damped liquid, =1 critically damped)
    bool initialized = false;

    void snap(float v) noexcept {
        value = v;
        target = v;
        velocity = 0.0f;
        initialized = true;
    }

    void set_target(float t, bool reduced_motion = false) noexcept {
        if (!initialized || reduced_motion) {
            snap(t);
            return;
        }
        target = t;
    }

    void impulse(float dv) noexcept {
        velocity += dv;
    }

    bool is_settled(float pos_eps = 0.18f, float vel_eps = 1.2f) const noexcept {
        return std::fabs(value - target) <= pos_eps && std::fabs(velocity) <= vel_eps;
    }

    // Advances the ODE analytically by dt seconds; returns true if still moving.
    bool step(float dt, bool reduced_motion = false) noexcept {
        if (!initialized || reduced_motion) {
            snap(target);
            return false;
        }
        if (is_settled()) {
            value = target;
            velocity = 0.0f;
            return false;
        }
        if (dt <= 0.0f) return true;
        if (dt > 0.05f) dt = 0.05f;

        const float d0 = value - target;
        const float v0 = velocity;
        const float w0 = omega0;

        if (std::fabs(zeta - 1.0f) < 1e-3f) {
            // Critically damped closed-form solution: zero overshoot, optimal settling time.
            const float e = fast_exp_neg(w0 * dt);
            const float c2 = v0 + w0 * d0;
            value    = target + e * (d0 + c2 * dt);
            velocity = e * (v0 - w0 * c2 * dt);
        } else if (zeta < 1.0f) {
            // Under-damped liquid spring solution: organic damped harmonic glide.
            const float wd = w0 * std::sqrt(1.0f - zeta * zeta);
            const float decay = fast_exp_neg(zeta * w0 * dt);
            float s = 0.0f, c = 1.0f;
            fast_sin_cos(wd * dt, s, c);
            const float A = d0;
            const float B = (v0 + zeta * w0 * d0) / wd;
            const float disp = decay * (A * c + B * s);
            value    = target + disp;
            velocity = decay * ((B * wd - A * zeta * w0) * c - (A * wd + B * zeta * w0) * s);
        } else {
            // Over-damped closed-form dual-root solution.
            const float disc = std::sqrt(zeta * zeta - 1.0f);
            const float r1 = w0 * (zeta - disc);
            const float r2 = w0 * (zeta + disc);
            const float c2 = (v0 + r1 * d0) / (r1 - r2);
            const float c1 = d0 - c2;
            const float e1 = fast_exp_neg(r1 * dt);
            const float e2 = fast_exp_neg(r2 * dt);
            value    = target + c1 * e1 + c2 * e2;
            velocity = -c1 * r1 * e1 - c2 * r2 * e2;
        }

        if (is_settled()) {
            value = target;
            velocity = 0.0f;
            return false;
        }
        return true;
    }
};

// Coupled 4-channel spring morphing a Liquid Glass lens rectangle smoothly across items/tabs.
struct LiquidRectSpring {
    LiquidSpring left{ 0, 0, 0, 28.0f, 0.84f, false };
    LiquidSpring top{ 0, 0, 0, 28.0f, 0.84f, false };
    LiquidSpring right{ 0, 0, 0, 28.0f, 0.84f, false };
    LiquidSpring bottom{ 0, 0, 0, 28.0f, 0.84f, false };
    LiquidSpring alpha{ 0, 0, 0, 24.0f, 1.0f, false };

    void configure(float w0, float z) noexcept {
        left.omega0 = top.omega0 = right.omega0 = bottom.omega0 = w0;
        left.zeta   = top.zeta   = right.zeta   = bottom.zeta   = z;
    }

    void snap(const RECT& r, float a) noexcept {
        left.snap(static_cast<float>(r.left));
        top.snap(static_cast<float>(r.top));
        right.snap(static_cast<float>(r.right));
        bottom.snap(static_cast<float>(r.bottom));
        alpha.snap(a);
    }

    void set_target(const RECT& r, float a, bool reduced_motion) noexcept {
        if (!left.initialized || alpha.value < 0.02f || reduced_motion) {
            left.snap(static_cast<float>(r.left));
            top.snap(static_cast<float>(r.top));
            right.snap(static_cast<float>(r.right));
            bottom.snap(static_cast<float>(r.bottom));
            alpha.set_target(a, reduced_motion);
            return;
        }
        left.set_target(static_cast<float>(r.left), reduced_motion);
        top.set_target(static_cast<float>(r.top), reduced_motion);
        right.set_target(static_cast<float>(r.right), reduced_motion);
        bottom.set_target(static_cast<float>(r.bottom), reduced_motion);
        alpha.set_target(a, reduced_motion);
    }

    bool step(float dt, bool reduced_motion) noexcept {
        bool m = false;
        m |= left.step(dt, reduced_motion);
        m |= top.step(dt, reduced_motion);
        m |= right.step(dt, reduced_motion);
        m |= bottom.step(dt, reduced_motion);
        m |= alpha.step(dt, reduced_motion);
        return m;
    }

    RECT current_rect() const noexcept {
        return {
            static_cast<LONG>(std::lround(left.value)),
            static_cast<LONG>(std::lround(top.value)),
            static_cast<LONG>(std::lround(right.value)),
            static_cast<LONG>(std::lround(bottom.value))
        };
    }

    float speed_norm() const noexcept {
        float v2 = left.velocity * left.velocity + top.velocity * top.velocity;
        return std::min(1.0f, std::sqrt(v2) * 0.0012f);
    }
};

struct LiquidGlassStyle {
    COLORREF base_tint;       // Core glass tint color
    COLORREF rim_specular;    // Fresnel / Blinn-Phong caustic rim color
    COLORREF bounce_tint;     // Bottom internal-refraction bounce tint
    float base_alpha;         // Interior translucency [0..1]
    float rim_strength;       // Fresnel specular edge strength [0..1]
    float radius_px;          // Corner radius
    float bevel_px;           // Curved meniscus rim thickness (optics band)
    bool dark;
};

// Zero-allocation reusable 32-bit premultiplied DIB renderer for analytical Liquid Glass pills.
// Computes exact 2D rounded-box SDF, meniscus surface normal, Schlick Fresnel reflectance (n=1.52),
// and cursor-reactive Blinn-Phong specular caustic on the bevel perimeter, composited via AlphaBlend.
class LiquidGlassRenderer {
public:
    LiquidGlassRenderer() = default;
    ~LiquidGlassRenderer();

    void release();
    void set_enabled(bool enabled) noexcept {
        enabled_ = enabled;
        if (!enabled_) release();
    }
    bool is_enabled() const noexcept { return enabled_; }

    // Renders a Liquid Glass pill onto dst_hdc at rect r, tracking light_pt (client coordinates).
    void draw_pill(
        HDC dst_hdc,
        const RECT& r,
        POINT light_pt,
        const LiquidGlassStyle& style,
        float opacity_scale = 1.0f,
        float velocity_glow = 0.0f
    );

private:
    bool ensure_surface(int w, int h);

    HDC mem_dc_ = nullptr;
    HBITMAP dib_ = nullptr;
    uint32_t* pixels_ = nullptr;
    int cap_w_ = 0;
    int cap_h_ = 0;
    bool enabled_ = true;
};

bool is_windows_reduced_motion();
UINT query_display_anim_interval_ms() noexcept;

} // namespace LiquidMath
