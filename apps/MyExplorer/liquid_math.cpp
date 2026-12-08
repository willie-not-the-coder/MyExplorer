#include "liquid_math.hpp"
#include "theme.hpp"

#include <algorithm>
#include <emmintrin.h>

namespace LiquidMath {

namespace {

// Schlick Fresnel F0 for soda-lime/borosilicate optical glass (n1 = 1.0, n2 = 1.52).
constexpr float kFresnelF0 = 0.04258f;

inline uint8_t clamp_u8(float v) noexcept {
    int iv = static_cast<int>(v + 0.5f);
    return static_cast<uint8_t>(iv < 0 ? 0 : (iv > 255 ? 255 : iv));
}

inline uint32_t pack_premul_bgra(float r, float g, float b, float a) noexcept {
    float ca = (a < 0.0f) ? 0.0f : ((a > 1.0f) ? 1.0f : a);
    uint32_t pa = clamp_u8(ca * 255.0f);
    uint32_t pr = clamp_u8(r * ca);
    uint32_t pg = clamp_u8(g * ca);
    uint32_t pb = clamp_u8(b * ca);
    if (pr > pa) pr = pa;
    if (pg > pa) pg = pa;
    if (pb > pa) pb = pa;
    return (pa << 24) | (pr << 16) | (pg << 8) | pb;
}

inline void fill_u32_sse2(uint32_t* dst, int count, uint32_t val) noexcept {
    if (count <= 0) return;
    __m128i v = _mm_set1_epi32(static_cast<int>(val));
    int i = 0;
    for (; i + 4 <= count; i += 4) {
        _mm_storeu_si128(reinterpret_cast<__m128i*>(dst + i), v);
    }
    for (; i < count; ++i) dst[i] = val;
}

// SSE2 vectorized premultiplied linear blend across a flat scanline span:
// out_pm(x) = clamp(base_pm + diff_pm * gx_lut[x], 0, pa) with constant alpha pa.
inline void fill_glow_span_sse2(
    uint32_t* dst,
    const float* gx_lut,
    int x0,
    int x1,
    float row_r,
    float row_g,
    float row_b,
    float rim_r,
    float rim_g,
    float rim_b,
    float gy_glow,
    float alpha_clamped
) noexcept {
    if (x0 >= x1) return;
    const uint32_t pa = clamp_u8(alpha_clamped * 255.0f);
    if (gy_glow <= 0.0005f) {
        fill_u32_sse2(dst + x0, x1 - x0, pack_premul_bgra(row_r, row_g, row_b, alpha_clamped));
        return;
    }

    const float br = row_r * alpha_clamped;
    const float bg = row_g * alpha_clamped;
    const float bb = row_b * alpha_clamped;
    const float dr = (rim_r - row_r) * alpha_clamped * gy_glow;
    const float dg = (rim_g - row_g) * alpha_clamped * gy_glow;
    const float db = (rim_b - row_b) * alpha_clamped * gy_glow;

    const __m128 v_zero   = _mm_setzero_ps();
    const __m128 v_max_pa = _mm_set1_ps(static_cast<float>(pa));
    const __m128 v_br     = _mm_set1_ps(br);
    const __m128 v_bg     = _mm_set1_ps(bg);
    const __m128 v_bb     = _mm_set1_ps(bb);
    const __m128 v_dr     = _mm_set1_ps(dr);
    const __m128 v_dg     = _mm_set1_ps(dg);
    const __m128 v_db     = _mm_set1_ps(db);
    const __m128i v_amask = _mm_set1_epi32(static_cast<int>(pa << 24));

    int fx = x0;
    for (; fx + 4 <= x1; fx += 4) {
        __m128 vg  = _mm_loadu_ps(gx_lut + fx);
        __m128 vr  = _mm_min_ps(v_max_pa, _mm_max_ps(v_zero, _mm_add_ps(v_br, _mm_mul_ps(v_dr, vg))));
        __m128 vgc = _mm_min_ps(v_max_pa, _mm_max_ps(v_zero, _mm_add_ps(v_bg, _mm_mul_ps(v_dg, vg))));
        __m128 vb  = _mm_min_ps(v_max_pa, _mm_max_ps(v_zero, _mm_add_ps(v_bb, _mm_mul_ps(v_db, vg))));
        __m128i ir = _mm_cvtps_epi32(vr);
        __m128i ig = _mm_cvtps_epi32(vgc);
        __m128i ib = _mm_cvtps_epi32(vb);
        __m128i px = _mm_or_si128(v_amask,
                     _mm_or_si128(_mm_slli_epi32(ir, 16),
                     _mm_or_si128(_mm_slli_epi32(ig, 8), ib)));
        _mm_storeu_si128(reinterpret_cast<__m128i*>(dst + fx), px);
    }
    const float max_paf = static_cast<float>(pa);
    for (; fx < x1; ++fx) {
        float g = gx_lut[fx];
        uint32_t pr = clamp_u8(std::clamp(br + dr * g, 0.0f, max_paf));
        uint32_t pg = clamp_u8(std::clamp(bg + dg * g, 0.0f, max_paf));
        uint32_t pb = clamp_u8(std::clamp(bb + db * g, 0.0f, max_paf));
        dst[fx] = (pa << 24) | (pr << 16) | (pg << 8) | pb;
    }
}

inline float pow5(float x) noexcept {
    float x2 = x * x;
    return x2 * x2 * x;
}

// C2-continuous quintic Hermite smoothstep (1st & 2nd derivatives vanish at 0 and 1).
inline float smoothstep5(float t) noexcept {
    if (t <= 0.0f) return 0.0f;
    if (t >= 1.0f) return 1.0f;
    return t * t * t * (t * (t * 6.0f - 15.0f) + 10.0f);
}

} // namespace

bool is_windows_reduced_motion() {
    BOOL enabled = TRUE;
    if (SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &enabled, 0)) {
        return enabled == FALSE;
    }
    return false;
}

UINT query_display_anim_interval_ms() noexcept {
    DEVMODEW dm{};
    dm.dmSize = sizeof(dm);
    if (EnumDisplaySettingsW(nullptr, ENUM_CURRENT_SETTINGS, &dm) && dm.dmDisplayFrequency >= 30) {
        UINT ms = 1000u / dm.dmDisplayFrequency;
        return std::clamp(ms, 8u, 16u);
    }
    return 16u;
}

LiquidGlassRenderer::~LiquidGlassRenderer() {
    release();
}

void LiquidGlassRenderer::release() {
    if (mem_dc_) { DeleteDC(mem_dc_); mem_dc_ = nullptr; }
    if (dib_) { DeleteObject(dib_); dib_ = nullptr; }
    pixels_ = nullptr;
    cap_w_ = cap_h_ = 0;
}

bool LiquidGlassRenderer::ensure_surface(int w, int h) {
    if (w <= cap_w_ && h <= cap_h_ && mem_dc_ && dib_ && pixels_) return true;
    int nw = std::max(w, std::max(cap_w_, 128));
    int nh = std::max(h, std::max(cap_h_, 48));
    release();

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = nw;
    bmi.bmiHeader.biHeight = -nh; // Top-down 32-bit BGRA DIB
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    HDC screen = GetDC(nullptr);
    mem_dc_ = CreateCompatibleDC(screen);
    void* bits = nullptr;
    dib_ = CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    ReleaseDC(nullptr, screen);

    if (!mem_dc_ || !dib_ || !bits) {
        release();
        return false;
    }
    SelectObject(mem_dc_, dib_);
    pixels_ = static_cast<uint32_t*>(bits);
    cap_w_ = nw;
    cap_h_ = nh;
    return true;
}

void LiquidGlassRenderer::draw_pill(
    HDC dst_hdc,
    const RECT& r,
    POINT light_pt,
    const LiquidGlassStyle& style,
    float opacity_scale,
    float velocity_glow
) {
    const int w = r.right - r.left;
    const int h = r.bottom - r.top;
    if (w <= 2 || h <= 2 || opacity_scale <= 0.01f) return;
    if (!enabled_) {
        // Fast native flat rounded pill using stock DC_BRUSH/DC_PEN: 0 GDI handle allocs, 0 bytes DIB, < 1.5 us.
        // Pre-blend base_tint against the native dark/light canvas at base_alpha * opacity_scale so flat mode
        // matches Windows 11 Fluent surface contrast without harsh solid boxes.
        float a = std::clamp(style.base_alpha * opacity_scale, 0.0f, 1.0f);
        int bg_r = style.dark ? 0x1C : 0xFC;
        int bg_g = style.dark ? 0x1C : 0xFC;
        int bg_b = style.dark ? 0x1E : 0xFD;
        int fr = bg_r + static_cast<int>((static_cast<int>(GetRValue(style.base_tint)) - bg_r) * a + 0.5f);
        int fg = bg_g + static_cast<int>((static_cast<int>(GetGValue(style.base_tint)) - bg_g) * a + 0.5f);
        int fb = bg_b + static_cast<int>((static_cast<int>(GetBValue(style.base_tint)) - bg_b) * a + 0.5f);
        COLORREF fill_col = RGB(std::clamp(fr, 0, 255), std::clamp(fg, 0, 255), std::clamp(fb, 0, 255));
        bool draw_border = (style.base_alpha >= 0.65f);
        int rad = myexplorer_effective_corner_radius(static_cast<int>(std::lround(style.radius_px * 2.0f)));
        HGDIOBJ ob = SelectObject(dst_hdc, GetStockObject(DC_BRUSH));
        HGDIOBJ op = SelectObject(dst_hdc, GetStockObject(draw_border ? DC_PEN : NULL_PEN));
        SetDCBrushColor(dst_hdc, fill_col);
        if (draw_border) {
            SetDCPenColor(dst_hdc, style.dark ? RGB(0x3C, 0x42, 0x4C) : RGB(0xC8, 0xD0, 0xDA));
        }
        if (rad <= 0) Rectangle(dst_hdc, r.left, r.top, r.right, r.bottom);
        else RoundRect(dst_hdc, r.left, r.top, r.right, r.bottom, rad, rad);
        SelectObject(dst_hdc, ob);
        SelectObject(dst_hdc, op);
        return;
    }
    if (!ensure_surface(w, h)) return;

    const float base_r = static_cast<float>(GetRValue(style.base_tint));
    const float base_g = static_cast<float>(GetGValue(style.base_tint));
    const float base_b = static_cast<float>(GetBValue(style.base_tint));

    const float rim_r  = static_cast<float>(GetRValue(style.rim_specular));
    const float rim_g  = static_cast<float>(GetGValue(style.rim_specular));
    const float rim_b  = static_cast<float>(GetBValue(style.rim_specular));

    const float bnc_r  = static_cast<float>(GetRValue(style.bounce_tint));
    const float bnc_g  = static_cast<float>(GetGValue(style.bounce_tint));
    const float bnc_b  = static_cast<float>(GetBValue(style.bounce_tint));

    const float half_w = 0.5f * static_cast<float>(w);
    const float half_h = 0.5f * static_cast<float>(h);
    const float requested_radius = static_cast<float>(myexplorer_effective_corner_radius(
        static_cast<int>(std::lround(style.radius_px))));
    const float rad = std::min(requested_radius, std::min(half_w, half_h) - 0.5f);
    const float bx = half_w - rad - 0.5f;
    const float by = half_h - rad - 0.5f;
    const float bevel = std::max(1.25f, style.bevel_px);
    const float inv_bevel = 1.0f / bevel;
    const float inv_h = 1.0f / static_cast<float>(h);

    // 3D studio light position tracking the cursor above the glass plane.
    const float lx_px    = static_cast<float>(light_pt.x - r.left);
    const float lx_local = lx_px - half_w;
    const float ly_local = static_cast<float>(light_pt.y - r.top) - half_h;

    // Velocity-coupled optical energy boost for gliding liquid lens.
    const float rim_boost = style.rim_strength * (1.0f + 0.34f * velocity_glow);

    // Separable 3-sigma support-bounded Gaussian cursor refraction field: G(x,y) = Gx(x) * Gy(y)
    // and separable optical specular caustic: S(x,y) = Sx(x) * Sy(y) where cos^16(theta) ~= exp(-dx^2 / (2 * 55^2)).
    // Both 1D LUTs reduce O(W*H) transcendental ops to O(W+H) and enable 100% SSE2 scanlines across body and bevels.
    constexpr float kInvTwoSigma2     = 1.0f / (2.0f * 96.0f * 96.0f);
    constexpr float kInvTwoSpecSigma2 = 1.0f / (2.0f * 55.0f * 55.0f);
    constexpr float kGlowRadius = 288.0f;
    constexpr float kSpecRadius = 168.0f;
    const float sheen_strength = (style.dark ? 0.16f : 0.20f) * (1.0f + 0.28f * velocity_glow);

    alignas(16) float gx_stack[2048];
    alignas(16) float sx_stack[2048];
    const bool use_stack = (w <= 2048);
    float* gx_lut = use_stack ? gx_stack : new float[w];
    float* sx_lut = use_stack ? sx_stack : new float[w];

    const int glow_l = std::clamp(static_cast<int>(std::floor(lx_px - kGlowRadius)), 0, w);
    const int glow_r = std::clamp(static_cast<int>(std::ceil(lx_px + kGlowRadius)), 0, w);
    if (glow_l > 0) std::memset(gx_lut, 0, static_cast<size_t>(glow_l) * sizeof(float));
    for (int x = glow_l; x < glow_r; ++x) {
        float dx = ((static_cast<float>(x) + 0.5f) - half_w) - lx_local;
        gx_lut[x] = fast_exp_neg(dx * dx * kInvTwoSigma2);
    }
    if (glow_r < w) std::memset(gx_lut + glow_r, 0, static_cast<size_t>(w - glow_r) * sizeof(float));

    const int spec_l = std::clamp(static_cast<int>(std::floor(lx_px - kSpecRadius)), 0, w);
    const int spec_r = std::clamp(static_cast<int>(std::ceil(lx_px + kSpecRadius)), 0, w);
    if (rim_boost > 0.001f) {
        if (spec_l > 0) std::memset(sx_lut, 0, static_cast<size_t>(spec_l) * sizeof(float));
        for (int x = spec_l; x < spec_r; ++x) {
            float dx = ((static_cast<float>(x) + 0.5f) - half_w) - lx_local;
            sx_lut[x] = fast_exp_neg(dx * dx * kInvTwoSpecSigma2);
        }
        if (spec_r < w) std::memset(sx_lut + spec_r, 0, static_cast<size_t>(w - spec_r) * sizeof(float));
    }

    // Safe interior rectangle: guarantees qx < -bevel - 1.5 so horizontal bevel rows have exact constant SDF.
    const int inner_top   = std::min(h, static_cast<int>(std::ceil(bevel + 1.0f)));
    const int inner_bot   = std::max(inner_top, h - static_cast<int>(std::ceil(bevel + 1.0f)));
    const int inner_left  = std::min(w, static_cast<int>(std::ceil(rad + bevel + 2.0f)));
    const int inner_right = std::max(inner_left, w - static_cast<int>(std::ceil(rad + bevel + 2.0f)));
    const float base_a_scaled = std::clamp(style.base_alpha * opacity_scale, 0.0f, 1.0f);

    for (int y = 0; y < h; ++y) {
        uint32_t* row = pixels_ + static_cast<size_t>(y) * cap_w_;
        const float py = (static_cast<float>(y) + 0.5f) - half_h;
        const float ay = std::fabs(py);
        const float qy = ay - by;
        const float sign_y = (py < 0.0f) ? -1.0f : 1.0f;
        const float v_norm = static_cast<float>(y) * inv_h; // 0 at top, 1 at bottom
        const float dy = py - ly_local;
        const float abs_dy = std::fabs(dy);
        const float gy_glow = (abs_dy <= kGlowRadius)
            ? (fast_exp_neg(dy * dy * kInvTwoSigma2) * sheen_strength)
            : 0.0f;
        const float sy_spec = (rim_boost > 0.001f && abs_dy <= kSpecRadius)
            ? fast_exp_neg(dy * dy * kInvTwoSpecSigma2)
            : 0.0f;

        // Smooth continuous vertical optical transmission gradient across the crystal body.
        const float inv_v = 1.0f - v_norm;
        const float top_sheen = inv_v * inv_v * (style.dark ? 0.11f : 0.16f);
        const float bot_bounce = v_norm * v_norm * (style.dark ? 0.08f : 0.06f);
        const float row_r = base_r + (rim_r - base_r) * top_sheen + (bnc_r - base_r) * bot_bounce;
        const float row_g = base_g + (rim_g - base_g) * top_sheen + (bnc_g - base_g) * bot_bounce;
        const float row_b = base_b + (rim_b - base_b) * top_sheen + (bnc_b - base_b) * bot_bounce;

        const bool in_flat_y = (y >= inner_top && y < inner_bot);

        for (int x = 0; x < w; ++x) {
            if (x == inner_left && inner_left < inner_right) {
                if (in_flat_y) {
                    // Fast flat interior span: constant SSE2 fill outside 3-sigma + SSE2 blend inside.
                    const uint32_t flat_px = pack_premul_bgra(row_r, row_g, row_b, base_a_scaled);
                    if (gy_glow <= 0.0005f || glow_r <= inner_left || glow_l >= inner_right) {
                        fill_u32_sse2(row + inner_left, inner_right - inner_left, flat_px);
                    } else {
                        int gl = std::max(inner_left, glow_l);
                        int gr = std::min(inner_right, glow_r);
                        fill_u32_sse2(row + inner_left, gl - inner_left, flat_px);
                        fill_glow_span_sse2(row, gx_lut, gl, gr, row_r, row_g, row_b, rim_r, rim_g, rim_b, gy_glow, base_a_scaled);
                        fill_u32_sse2(row + gr, inner_right - gr, flat_px);
                    }
                } else {
                    // Fast straight horizontal bevel span: 100% SSE2, zero per-pixel sqrt/pow16.
                    const float d = qy - rad;
                    if (d >= 0.5f) {
                        std::memset(row + inner_left, 0, static_cast<size_t>(inner_right - inner_left) * sizeof(uint32_t));
                    } else {
                        const float cov = (d <= -0.5f) ? 1.0f : (0.5f - d);
                        if (d <= -bevel || rim_boost <= 0.001f) {
                            const float a_cov = base_a_scaled * cov;
                            const uint32_t flat_px = pack_premul_bgra(row_r, row_g, row_b, a_cov);
                            if (gy_glow <= 0.0005f || glow_r <= inner_left || glow_l >= inner_right) {
                                fill_u32_sse2(row + inner_left, inner_right - inner_left, flat_px);
                            } else {
                                int gl = std::max(inner_left, glow_l);
                                int gr = std::min(inner_right, glow_r);
                                fill_u32_sse2(row + inner_left, gl - inner_left, flat_px);
                                fill_glow_span_sse2(row, gx_lut, gl, gr, row_r, row_g, row_b, rim_r, rim_g, rim_b, gy_glow, a_cov);
                                fill_u32_sse2(row + gr, inner_right - gr, flat_px);
                            }
                        } else {
                            const float u = 1.0f + d * inv_bevel;
                            const float s_u = smoothstep5(u);
                            const float sin_phi = s_u * 0.94f;
                            const float cos_phi = std::sqrt(std::max(0.01f, 1.0f - sin_phi * sin_phi));
                            const float ny = sign_y * sin_phi;
                            const float fresnel = kFresnelF0 + (1.0f - kFresnelF0) * pow5(1.0f - cos_phi);
                            const float top_dir = std::max(0.0f, -ny) * 0.78f + std::max(0.0f, ny) * 0.14f;
                            const float base_glint = std::min(1.0f, s_u * fresnel * (0.20f + top_dir) * rim_boost);
                            const float bot_tint_w = (ny > 0.0f) ? (s_u * 0.12f * rim_boost) : 0.0f;

                            const float rb_r = row_r + (bnc_r - row_r) * bot_tint_w;
                            const float rb_g = row_g + (bnc_g - row_g) * bot_tint_w;
                            const float rb_b = row_b + (bnc_b - row_b) * bot_tint_w;
                            const float er = rb_r + (rim_r - rb_r) * base_glint;
                            const float eg = rb_g + (rim_g - rb_g) * base_glint;
                            const float eb = rb_b + (rim_b - rb_b) * base_glint;
                            const float ea = std::min(1.0f, (style.base_alpha + base_glint * 0.16f) * opacity_scale) * cov;
                            const uint32_t rim_flat_px = pack_premul_bgra(er, eg, eb, ea);

                            const float spec_gain = s_u * s_u * sy_spec * 0.36f * rim_boost;
                            const float combined_gain = gy_glow * (1.0f - base_glint) + spec_gain;
                            if (combined_gain <= 0.001f || glow_r <= inner_left || glow_l >= inner_right) {
                                fill_u32_sse2(row + inner_left, inner_right - inner_left, rim_flat_px);
                            } else {
                                int gl = std::max(inner_left, glow_l);
                                int gr = std::min(inner_right, glow_r);
                                fill_u32_sse2(row + inner_left, gl - inner_left, rim_flat_px);
                                // Blend SSE2 using sx_lut inside specular support or gx_lut across glow support.
                                if (spec_gain > 0.002f && spec_r > gl && spec_l < gr) {
                                    int sl = std::max(gl, spec_l);
                                    int sr = std::min(gr, spec_r);
                                    if (sl > gl) {
                                        fill_glow_span_sse2(row, gx_lut, gl, sl, er, eg, eb, rim_r, rim_g, rim_b, gy_glow * (1.0f - base_glint), ea);
                                    }
                                    fill_glow_span_sse2(row, sx_lut, sl, sr, er, eg, eb, rim_r, rim_g, rim_b, combined_gain, std::min(1.0f, ea + spec_gain * 0.12f * cov));
                                    if (gr > sr) {
                                        fill_glow_span_sse2(row, gx_lut, sr, gr, er, eg, eb, rim_r, rim_g, rim_b, gy_glow * (1.0f - base_glint), ea);
                                    }
                                } else {
                                    fill_glow_span_sse2(row, gx_lut, gl, gr, er, eg, eb, rim_r, rim_g, rim_b, gy_glow * (1.0f - base_glint), ea);
                                }
                                fill_u32_sse2(row + gr, inner_right - gr, rim_flat_px);
                            }
                        }
                    }
                }
                x = inner_right - 1;
                continue;
            }

            const float px = (static_cast<float>(x) + 0.5f) - half_w;
            const float ax = std::fabs(px);
            const float qx = ax - bx;

            // Exact 2D rounded-box Signed Distance Field (Inigo Quilez) + vertical analytic gradient.
            float d = 0.0f;
            float gy = 0.0f;
            if (qx > 0.0f && qy > 0.0f) {
                float len2 = qx * qx + qy * qy;
                float inv_len = fast_inv_sqrt(len2);
                float len = len2 * inv_len;
                d = len - rad;
                gy = sign_y * qy * inv_len;
            } else if (qx > qy) {
                d = qx - rad;
                gy = 0.0f;
            } else {
                d = qy - rad;
                gy = sign_y;
            }

            if (d >= 0.5f) {
                row[x] = 0;
                continue;
            }

            // Razor-sharp 1px subpixel anti-aliased edge coverage.
            float cov = (d <= -0.5f) ? 1.0f : (0.5f - d);

            float glow = gy_glow * gx_lut[x];
            float body_r = row_r + (rim_r - row_r) * glow;
            float body_g = row_g + (rim_g - row_g) * glow;
            float body_b = row_b + (rim_b - row_b) * glow;

            if (d <= -bevel || rim_boost <= 0.001f) {
                row[x] = pack_premul_bgra(body_r, body_g, body_b, base_a_scaled * cov);
                continue;
            }

            // C2-continuous crystal micro-chamfer: envelope s_u = 0 at d = -bevel guarantees zero inner seam.
            float u = 1.0f + d * inv_bevel;
            float s_u = smoothstep5(u);
            float sin_phi = s_u * 0.94f;
            float cos_phi = std::sqrt(std::max(0.01f, 1.0f - sin_phi * sin_phi));
            float ny = gy * sin_phi;

            // Schlick's Fresnel reflectance F(theta) = F0 + (1 - F0) * (1 - cos(theta))^5.
            float fresnel = kFresnelF0 + (1.0f - kFresnelF0) * pow5(1.0f - cos_phi);
            float spec = (sy_spec > 0.0f) ? (sy_spec * sx_lut[x] * s_u) : 0.0f;

            // Delicate top-catching crystal glint + soft bottom internal refraction bounce.
            float top_dir = std::max(0.0f, -ny) * 0.78f + std::max(0.0f, ny) * 0.14f;
            float edge_glint = std::min(1.0f, s_u * (fresnel * (0.20f + top_dir) + spec * 0.36f) * rim_boost);
            if (ny > 0.0f) {
                float bw = s_u * 0.12f * rim_boost;
                body_r += (bnc_r - body_r) * bw;
                body_g += (bnc_g - body_g) * bw;
                body_b += (bnc_b - body_b) * bw;
            }

            float out_r = body_r + (rim_r - body_r) * edge_glint;
            float out_g = body_g + (rim_g - body_g) * edge_glint;
            float out_b = body_b + (rim_b - body_b) * edge_glint;
            float out_a = std::min(1.0f, (style.base_alpha + edge_glint * 0.16f) * opacity_scale) * cov;
            row[x] = pack_premul_bgra(out_r, out_g, out_b, out_a);
        }
    }

    if (!use_stack) {
        delete[] gx_lut;
        delete[] sx_lut;
    }

    BLENDFUNCTION bf{};
    bf.BlendOp = AC_SRC_OVER;
    bf.BlendFlags = 0;
    bf.SourceConstantAlpha = 255;
    bf.AlphaFormat = AC_SRC_ALPHA;
    AlphaBlend(dst_hdc, r.left, r.top, w, h, mem_dc_, 0, 0, w, h, bf);
}

} // namespace LiquidMath
