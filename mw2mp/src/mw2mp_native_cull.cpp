// A native version of the game's bounds-tree frustum culling, verified against the original in a checked phase
// before it runs on its own. Port of bo2-360-nx's bo2zm_native_cull.cpp (2.0x per call there) to MW2's simpler tree
// walk (no occluders).
//
// What the game does
// ------------------
// Campaign sub_823D1598 / multiplayer sub_8240DDA0 (same 250 instructions, only the addresses differ), called by
// sub_823D19E8 / its twin with r3 = the root node and r4 = a plane list:
//   - Plane list: up to 16 plane pointers at +0, the count at +64. Each plane: the plane (aligned 16 bytes) and a
//     sign vector at +16 (+-1 per axis, the caller's fsel), so mid +- half * sign picks the box's far/near corner.
//   - Node: box midpoint (unaligned 16 bytes at +0) and half size (+12), both ANDed with kConstMask (drops w) and the
//     midpoint given w = 1 by adding kConstW; child count u16 at +24, children at node + [node + 36], 40 bytes each;
//     items in two lists: A (count +30, u16 indices at [node + 32]) and B (count +26, u16 indices from
//     [world + 72] + [node + 28] * 2; world = [kWorld]).
// For a node it:
//   1. per plane: lo = dot(plane, mid - half * sign), hi = dot(plane, mid + half * sign); the plane is kept (in its
//      frame at r1 + 96, the count at r1 + 160: the same layout as a plane list) when kConstKeep > lo; min of hi over
//      the planes, starting from kConstMin;
//   2. returns when that minimum is not above the float at kOutside (outside a plane);
//   3. no plane kept: every item of both lists is visible;
//   4. else, with children: each child with the kept planes;
//   5. else, each item not yet visible whose box (A at [world + 76] + index * 36, B at [world + 84] + index * 32: the
//      same midpoint/half-size pair) has min over the kept planes of dot(plane, mid + half * sign) above kConstKeep.
// Visible = byte 1 in two arrays whose pointers are in the thread's block ([r13 + 0] + kArrayA / kArrayB), shared
// by the workers culling other parts of the tree. It is a void function, but r3 travels back through two tail calls
// (sub_823D19E8, sub_823D1AB0), so the native version leaves the same r3: the node after steps 2 and 3, the last
// child's r3 after step 4, the B array pointer after step 5 when list B has items (lwzx r3), else the node.
//
// Natively: the same simde operations the generated code performs (mul then add for vmaddfp, dp_ps 0xFF, min_ps,
// cmpgt_ps), on the same byte order, with flush-to-zero switched as it switches it. The guard, as bo2: a checked call
// points the thread's two array pointers at a private zeroed pair, runs the game's function, keeps the arrays,
// zeroes them again and runs the native version on the same input; arrays and r3 must be equal. Then the pointers are
// put back and the game's function runs for real. The first kChecked top-level calls are checked, then one in
// kCheckEvery; a difference logs a MISMATCH and turns the native version off for the rest of the run. Items' boxes
// are scattered through the world's arrays, so the leaf loops prefetch kPrefetchAhead items ahead (bo2: a third of
// the item test's samples waited on that load).
//
// Profile (mp run 040): this loop took 3.5 % of Main + Backend.
//
// Occlusion culling (mw2mp_occlusion_cull, campaign)
// --------------------------------------------------
// Run mw2sp_068: the heavy spots are GPU-bound (dcburning's start 27.6 ms of GPU in a 29.8 ms frame) and the GPU's
// time follows triangles (~40 ns each), not pixels; the ring's follows draws. MW2's culling is portals + this frustum
// test, nothing for what buildings, walls or terrain hide. So the main view's culls also test each box against the
// depth of the last frame the GPU finished:
//   - Views: the scene function (sub_8238A288: view index r3, GfxViewParms r5 with projectionMatrix +64,
//     viewProjectionMatrix +128 (sub_8239C7D0 builds the frustum planes from it), origin +256, axis +272) runs once
//     per view and frame, before the culls it queues (worker command 10, waited inside it). View 0's matrices are
//     remembered (kHistory) and the frame's test context is set there.
//   - Depth: at the scene depth resolve the ring finds which remembered view the frame was drawn with by its
//     view-projection matrix in the vertex shader constants (rows 0-2 exact, row 3 absolute or camera-relative),
//     copies the depth into the job's readback buffer and, when the GPU is done, Publish reduces it to a map of
//     8x8-texel tiles (farthest and nearest occluder as view distances) and three halvings.
//   - Test: a box's 8 corners through that frame's matrix give its rectangle and nearest distance; hidden when every
//     tile of the rectangle has its farthest occluder nearer than the box. Conservative on purpose: occluders nearer
//     than kIgnoreNear (the weapon, people in front of the camera) do not count; the rectangle grows by the box's
//     drift since the map's frame, scaled by the parallax of the nearest occluder; a corner behind or near the camera,
//     a rectangle reaching outside the old view, a camera moved by more than kMaxMove or a map older than kMaxAge
//     views leave the box visible. Nodes are tested too, so a hidden node drops its whole subtree.
//   - Split screen (a view 1 seen lately) and the checked calls (compared with the game's run) do without it.
// The map is 2-4 frames old when used (the GPU's queue plus the game's lead), so something stepping out from behind
// cover can show a frame or two late; mw2mp_occlusion_cull false turns it off.

#include <algorithm>
#include <atomic>
#include <bit>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <mutex>
#include <vector>

#include <rex/cvar.h>
#include <rex/hook.h>
#include <rex/logging.h>
#include <rex/ppc/context.h>
#include <rex/ppc/intrinsics.h>  // simde and the generated code's byte order table (VectorMaskL)
#include <rex/runtime.h>
#include <rex/system/xmemory.h>

#include "mw2mp_occlusion.h"

REXCVAR_DEFINE_BOOL(mw2mp_native_cull, true, "MW2",
                    "The game's bounds-tree frustum culling in native code, checked against the game's own first "
                    "(\"[native_cull]\" lines). false = the game's code only")
    .lifecycle(rex::cvar::Lifecycle::kInitOnly);
REXCVAR_DEFINE_BOOL(mw2mp_occlusion_cull, true, "Graphics",
                    "Campaign: static models and world surfaces hidden behind the last finished frame's depth are not "
                    "drawn (main view, not split screen; needs mw2mp_native_cull). false = the game's culling only");

#if defined(MW2_CAMPAIGN) && MW2_CAMPAIGN
#define MW2_CULL_FN sub_823D1598
REX_EXTERN(__imp__sub_823D1598);
#else
#define MW2_CULL_FN sub_8240DDA0
REX_EXTERN(__imp__sub_8240DDA0);
#endif
#define MW2_CULL_CAT2(a, b) a##b
#define MW2_CULL_CAT(a, b) MW2_CULL_CAT2(a, b)
#define MW2_CULL_GAME MW2_CULL_CAT(__imp__, MW2_CULL_FN)

namespace {

using Clock = std::chrono::steady_clock;
using VI = simde__m128i;
using V = simde__m128;

#if defined(MW2_CAMPAIGN) && MW2_CAMPAIGN
constexpr uint32_t kWorld = 0x83C93464;      // [kWorld] = the world (lis r10,-31799; lwz r10,13412(r10))
constexpr uint32_t kConstMask = 0x83938980;  // v62: ANDed with the boxes
constexpr uint32_t kConstOne = 0x839387B0;   // v61 in the plane loop: ANDed with the "kept" compare
constexpr uint32_t kConstMin = 0x8203E980;   // v59: the minimum's start
constexpr uint32_t kConstW = 0x8203E970;     // v60: added to the midpoint
constexpr uint32_t kConstKeep = 0x8203E960;  // v58
constexpr uint32_t kOutside = 0x82003994;    // float: the minimum must be above it
constexpr uint32_t kArrayA = 32;             // offsets in the thread's block ([r13 + 0])
constexpr uint32_t kArrayB = 36;
#else
constexpr uint32_t kWorld = 0x83B3CBE4;
constexpr uint32_t kConstMask = 0x8379B860;
constexpr uint32_t kConstOne = 0x8379B610;
constexpr uint32_t kConstMin = 0x820551B0;
constexpr uint32_t kConstW = 0x820551A0;
constexpr uint32_t kConstKeep = 0x82055190;
constexpr uint32_t kOutside = 0x820015A4;
constexpr uint32_t kArrayA = 44;
constexpr uint32_t kArrayB = 48;
#endif
constexpr uint32_t kMaxPlanes = 16;        // the frame holds 16 plane pointers (r1 + 96 .. r1 + 160)
constexpr uint32_t kArrayBytes = 0x10000;  // 16-bit item indices
constexpr uint64_t kChecked = 2000;
constexpr uint64_t kCheckEvery = 1024;
constexpr uint32_t kPrefetchAhead = 4;

enum Mode : int { kNone, kOriginal };
thread_local int t_mode = kNone;  // inside a checked call's game run: its recursion is the game's too
thread_local bool t_no_occlusion = false;  // a checked call's native run: compared with the game's, so frustum only

std::atomic<int> g_phase{0};  // 0 checking, 1 native alone, 2 off
std::atomic<uint64_t> g_calls{0};
std::atomic<uint64_t> g_checked{0};
std::atomic<uint64_t> g_ns_original{0};
std::atomic<uint64_t> g_ns_native{0};
std::atomic<uint64_t> g_timed{0};
std::atomic<int64_t> g_last_report{0};
std::mutex g_check_mutex;  // the scratch arrays are shared by the checks
uint32_t g_scratch = 0;

inline uint32_t Read32(const uint8_t* base, uint32_t a) {
  uint32_t v;
  std::memcpy(&v, base + a, 4);
  return __builtin_bswap32(v);
}
inline uint16_t Read16(const uint8_t* base, uint32_t a) {
  uint16_t v;
  std::memcpy(&v, base + a, 2);
  return __builtin_bswap16(v);
}
inline void Write32(uint8_t* base, uint32_t a, uint32_t v) {
  v = __builtin_bswap32(v);
  std::memcpy(base + a, &v, 4);
}
inline uint64_t NsSince(Clock::time_point t) {
  return uint64_t(std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - t).count());
}
inline float ReadF(const uint8_t* base, uint32_t a) { return std::bit_cast<float>(Read32(base, a)); }

// --- Occlusion culling (see the header comment) ---------------------------------------------------------------------
namespace occl {

constexpr uint32_t kHistory = 8;     // main views remembered to match a depth copy with its frame
constexpr uint32_t kTile = 8;        // depth texels per map texel, each way
constexpr uint32_t kMaxWidth = 128;  // map texels: depth targets up to 1024x640
constexpr uint32_t kMaxHeight = 80;
constexpr uint32_t kLevels = 4;  // the map and three halvings: a rectangle reads at most ~4x4 texels
constexpr uint32_t kTexels = kMaxWidth * kMaxHeight * 4 / 3 + 64;
constexpr float kIgnoreNear = 96.0f;  // nearer occluders do not count (the weapon, people in front of the camera)
constexpr float kMinW = 8.0f;         // a box corner nearer than this to the camera: never hidden
constexpr float kMaxDrift = 12.0f;    // map texels a box's centre may have moved since the map's frame
constexpr float kMaxMove = 96.0f;     // units the camera may have moved since the map's frame
constexpr uint32_t kMaxAge = 8;       // main views a map stays usable
constexpr float kInfinity = 3.0e38f;

struct View {
  uint32_t sequence = 0;
  float vp[16] = {};  // viewProjectionMatrix, row vectors: clip = (x, y, z, 1) * vp
  float origin[3] = {};
  float a = 0, b = 0, c = 0, d = 0;  // depth of a point at view distance w: (a w + b) / (c w + d)
  bool reversed = false;             // depth falls with distance
  bool usable = false;               // a perspective projection that puts the view's forward point at the centre
};

struct Map {
  uint32_t sequence = 0;  // its view's; 0 = none
  View view;
  uint32_t width[kLevels] = {}, height[kLevels] = {}, offset[kLevels] = {};
  uint32_t texels = 0;
  float far[kTexels];   // per texel, view distance of the farthest occluder (a box behind it everywhere is hidden)
  float near[kTexels];  // and of the nearest (the parallax bound)
};

// The frame's test context, written by the main thread in the scene function's hook before view 0's culls are queued
// and read by the threads that run them. Two, alternating, so a cull still running from another caller never sees one
// being written.
struct Context {
  bool active = false;
  uint32_t array_a = 0;  // view 0's visibility array A: identifies its culls
  float vp[16] = {};     // the frame's own view-projection (drift)
  Map map;
};

std::mutex g_views_mutex;
View g_views[kHistory];  // by sequence % kHistory
uint32_t g_next_sequence = 1;
std::atomic<uint32_t> g_latest_view{0};
std::atomic<uint32_t> g_split{0};  // main views left in which a second view (split screen) was seen lately
std::mutex g_map_mutex;
Map g_latest;   // under g_map_mutex
Map g_staging;  // the ring thread's
Context g_contexts[2];
std::atomic<uint32_t> g_context{0};
bool g_logged_view = false;  // main thread
bool g_logged_map = false;   // ring thread
std::atomic<uint64_t> g_views_seen{0}, g_views_active{0}, g_maps{0}, g_no_match{0};
std::atomic<uint64_t> g_tests{0}, g_hidden{0}, g_nodes_hidden{0}, g_drifted{0}, g_outside{0};

inline float DepthAt(const View& v, float w) { return (v.a * w + v.b) / (v.c * w + v.d); }
inline float DistanceAt(const View& v, float z) {
  const float denominator = v.c * z - v.a;
  if (std::fabs(denominator) < 1e-9f) {
    return kInfinity;
  }
  const float w = (v.b - v.d * z) / denominator;
  return w > 0.0f && std::isfinite(w) ? w : kInfinity;
}
inline void Project(const float* m, float x, float y, float z, float& cx, float& cy, float& cw) {
  cx = x * m[0] + y * m[4] + z * m[8] + m[12];
  cy = x * m[1] + y * m[5] + z * m[9] + m[13];
  cw = x * m[3] + y * m[7] + z * m[11] + m[15];
}

View ReadView(const uint8_t* base, uint32_t parms) {
  View v;
  float p[16];
  for (uint32_t i = 0; i < 16; ++i) {
    v.vp[i] = ReadF(base, parms + 128 + 4 * i);
    p[i] = ReadF(base, parms + 64 + 4 * i);
  }
  for (uint32_t i = 0; i < 3; ++i) {
    v.origin[i] = ReadF(base, parms + 256 + 4 * i);
  }
  v.a = p[10];
  v.b = p[14];
  v.c = p[11];
  v.d = p[15];
  // The forward axis (+272) a hundred units out must land at the centre in front of the camera, and the projection be
  // a perspective one (w = view distance): what the test assumes.
  float fx, fy, fw;
  Project(v.vp, v.origin[0] + 100.0f * ReadF(base, parms + 272), v.origin[1] + 100.0f * ReadF(base, parms + 276),
          v.origin[2] + 100.0f * ReadF(base, parms + 280), fx, fy, fw);
  v.usable = std::fabs(v.c - 1.0f) < 1e-3f && std::fabs(v.d) < 1e-3f && fw > 50.0f && fw < 150.0f &&
             std::fabs(fx / fw) < 0.05f && std::fabs(fy / fw) < 0.05f;
  v.reversed = DepthAt(v, 10.0f) > DepthAt(v, 1000.0f);
  if (!g_logged_view) {
    g_logged_view = true;
    REXLOG_INFO("[occlusion] main view: projection z = ({} w + {}) / ({} w + {}), depth {} with distance; forward "
                "point at ({:.3f}, {:.3f}) w {:.1f}: {}",
                v.a, v.b, v.c, v.d, v.reversed ? "falls" : "rises", fx / fw, fy / fw, fw,
                v.usable ? "usable" : "NOT usable, occlusion culling stays off");
  }
  return v;
}

const Context& Current() { return g_contexts[g_context.load(std::memory_order_acquire) & 1]; }

// The scene function's hook (main thread), before the game's run: remembers view 0 and sets its culls' context.
void BeforeScene(uint8_t* base, uint32_t view_index, uint32_t parms, uint32_t world, bool native_alone) {
  if (view_index != 0) {
    if (view_index == 1) {
      g_split.store(120, std::memory_order_relaxed);  // two players
    }
    return;
  }
  const uint32_t split = g_split.load(std::memory_order_relaxed);
  if (split) {
    g_split.store(split - 1, std::memory_order_relaxed);
  }
  const bool on = REXCVAR_GET(mw2mp_occlusion_cull);
  const uint32_t which = (g_context.load(std::memory_order_relaxed) & 1) ^ 1;
  Context& c = g_contexts[which];
  c.active = false;
  if (on) {
    View v = ReadView(base, parms);
    {
      std::lock_guard lock(g_views_mutex);
      v.sequence = g_next_sequence++;
      g_views[v.sequence % kHistory] = v;
    }
    g_latest_view.store(v.sequence, std::memory_order_release);
    g_views_seen.fetch_add(1, std::memory_order_relaxed);
    if (v.usable && split == 0 && native_alone && world) {
      {
        std::lock_guard lock(g_map_mutex);
        if (g_latest.sequence && v.sequence - g_latest.sequence <= kMaxAge && c.map.sequence != g_latest.sequence) {
          const Map& m = g_latest;
          c.map.sequence = m.sequence;
          c.map.view = m.view;
          std::copy(std::begin(m.width), std::end(m.width), std::begin(c.map.width));
          std::copy(std::begin(m.height), std::end(m.height), std::begin(c.map.height));
          std::copy(std::begin(m.offset), std::end(m.offset), std::begin(c.map.offset));
          c.map.texels = m.texels;
          std::memcpy(c.map.far, m.far, sizeof(float) * m.texels);
          std::memcpy(c.map.near, m.near, sizeof(float) * m.texels);
        }
      }
      const float dx = v.origin[0] - c.map.view.origin[0], dy = v.origin[1] - c.map.view.origin[1],
                  dz = v.origin[2] - c.map.view.origin[2];
      c.active = c.map.sequence && v.sequence - c.map.sequence <= kMaxAge &&
                 dx * dx + dy * dy + dz * dz <= kMaxMove * kMaxMove;
      if (c.active) {
        std::memcpy(c.vp, v.vp, sizeof(c.vp));
        c.array_a = Read32(base, world + 48);  // sub_823D1AB0: view i's arrays are [world + 48 + 4i] and [world + 60 + 4i]
        g_views_active.fetch_add(1, std::memory_order_relaxed);
      }
    }
  }
  g_context.store(which, std::memory_order_release);
}

// Reads the rectangle [x0, x1) x [y0, y1) of level-0 texels at the level where it spans at most ~4x4 texels.
// false: it reaches outside the map's view.
bool Fetch(const Map& m, float fx0, float fy0, float fx1, float fy1, float& far, float& near) {
  const int x0 = int(std::floor(fx0)), y0 = int(std::floor(fy0));
  const int x1 = int(std::ceil(fx1)), y1 = int(std::ceil(fy1));
  if (!(x0 >= 0 && y0 >= 0 && x1 <= int(m.width[0]) && y1 <= int(m.height[0]) && x1 > x0 && y1 > y0)) {
    return false;
  }
  uint32_t level = 0;
  while (level + 1 < kLevels &&
         (((x1 - 1) >> level) - (x0 >> level) >= 4 || ((y1 - 1) >> level) - (y0 >> level) >= 4)) {
    ++level;
  }
  const int lx0 = x0 >> level, lx1 = (x1 - 1) >> level, ly0 = y0 >> level, ly1 = (y1 - 1) >> level;
  const uint32_t w = m.width[level];
  const float* f = m.far + m.offset[level];
  const float* n = m.near + m.offset[level];
  far = 0.0f;
  near = kInfinity;
  for (int y = ly0; y <= ly1; ++y) {
    for (int x = lx0; x <= lx1; ++x) {
      far = std::max(far, f[uint32_t(y) * w + uint32_t(x)]);
      near = std::min(near, n[uint32_t(y) * w + uint32_t(x)]);
    }
  }
  return true;
}

// A box (midpoint at +0, half size at +12, big-endian floats) against the context's map: true = hidden.
bool Hidden(const Context& c, const uint8_t* base, uint32_t box) {
  float mid[3], half[3];
  for (uint32_t i = 0; i < 3; ++i) {
    mid[i] = ReadF(base, box + 4 * i);
    half[i] = std::fabs(ReadF(base, box + 12 + 4 * i));
  }
  if (!(std::isfinite(mid[0] + mid[1] + mid[2] + half[0] + half[1] + half[2]))) {
    return false;
  }
  const Map& m = c.map;
  const float* vp = m.view.vp;
  float x0 = kInfinity, x1 = -kInfinity, y0 = kInfinity, y1 = -kInfinity, nearest = kInfinity;
  for (uint32_t k = 0; k < 8; ++k) {
    float cx, cy, cw;
    Project(vp, mid[0] + ((k & 1) ? half[0] : -half[0]), mid[1] + ((k & 2) ? half[1] : -half[1]),
            mid[2] + ((k & 4) ? half[2] : -half[2]), cx, cy, cw);
    if (!(cw > kMinW)) {
      return false;  // reaches behind or close to the camera
    }
    const float inverse = 1.0f / cw;
    x0 = std::min(x0, cx * inverse);
    x1 = std::max(x1, cx * inverse);
    y0 = std::min(y0, cy * inverse);
    y1 = std::max(y1, cy * inverse);
    nearest = std::min(nearest, cw);
  }
  g_tests.fetch_add(1, std::memory_order_relaxed);
  // Level-0 texels; Direct3D's NDC has +y up and row 0 at the top.
  const float w0 = float(m.width[0]), h0 = float(m.height[0]);
  const float tx0 = (x0 * 0.5f + 0.5f) * w0, tx1 = (x1 * 0.5f + 0.5f) * w0;
  const float ty0 = (0.5f - y1 * 0.5f) * h0, ty1 = (0.5f - y0 * 0.5f) * h0;
  // How far the centre has moved on screen since the map's frame.
  float ox, oy, ow, nx, ny, nw;
  Project(vp, mid[0], mid[1], mid[2], ox, oy, ow);
  Project(c.vp, mid[0], mid[1], mid[2], nx, ny, nw);
  if (!(nw > kMinW)) {
    return false;
  }
  const float drift = std::max(std::fabs(nx / nw - ox / ow) * 0.5f * w0, std::fabs(ny / nw - oy / ow) * 0.5f * h0);
  if (!(drift <= kMaxDrift)) {
    g_drifted.fetch_add(1, std::memory_order_relaxed);
    return false;
  }
  float far, near;
  if (!Fetch(m, tx0 - 1.0f, ty0 - 1.0f, tx1 + 1.0f, ty1 + 1.0f, far, near)) {
    g_outside.fetch_add(1, std::memory_order_relaxed);
    return false;
  }
  if (drift > 0.0f) {
    // Moving the camera shifts a nearer occluder more than the box: by up to (box distance / occluder distance)
    // times the box's own drift.
    const float grow = 1.0f + std::ceil(drift * std::max(1.0f, ow / std::max(near, kIgnoreNear)));
    if (!Fetch(m, tx0 - grow, ty0 - grow, tx1 + grow, ty1 + grow, far, near)) {
      g_outside.fetch_add(1, std::memory_order_relaxed);
      return false;
    }
  }
  return nearest > far * 1.02f + 8.0f;
}

void Report() {
  const uint64_t tests = g_tests.load(std::memory_order_relaxed);
  const uint64_t hidden = g_hidden.load(std::memory_order_relaxed);
  REXLOG_INFO("[occlusion] {}: {} depth maps, {} depth copies without a matching view; main views with a map {} of {}; "
              "{} boxes tested, {} hidden ({:.1f} %), {} whole nodes hidden; left visible: {} moved too far, {} outside "
              "the map's view (totals)",
              REXCVAR_GET(mw2mp_occlusion_cull) ? "on" : "off", g_maps.load(std::memory_order_relaxed),
              g_no_match.load(std::memory_order_relaxed), g_views_active.load(std::memory_order_relaxed),
              g_views_seen.load(std::memory_order_relaxed), tests, hidden,
              tests ? 100.0 * double(hidden) / double(tests) : 0.0, g_nodes_hidden.load(std::memory_order_relaxed),
              g_drifted.load(std::memory_order_relaxed), g_outside.load(std::memory_order_relaxed));
}

}  // namespace occl

inline VI Reverse() { return simde_mm_loadu_si128(reinterpret_cast<const VI*>(rex::ppc::VectorMaskL)); }
// lvx128: the aligned 16 bytes, in the generated code's register byte order.
inline VI LoadAligned(const uint8_t* base, uint32_t a) {
  return simde_mm_shuffle_epi8(simde_mm_load_si128(reinterpret_cast<const VI*>(base + (a & ~15u))), Reverse());
}
// lvlx128 a | lvrx128 a + 16: the 16 bytes at a, any alignment, in the same byte order.
inline VI LoadUnaligned(const uint8_t* base, uint32_t a) {
  return simde_mm_shuffle_epi8(simde_mm_loadu_si128(reinterpret_cast<const VI*>(base + a)), Reverse());
}
// vspltw128 v, 0 then stvewx128 and lwz: the guest element 0 as a word.
inline uint32_t Element0(VI v) { return uint32_t(simde_mm_cvtsi128_si32(simde_mm_shuffle_epi32(v, 0xFF))); }
inline float Element0F(V v) {
  const uint32_t w = Element0(simde_mm_castps_si128(v));
  float f;
  std::memcpy(&f, &w, 4);
  return f;
}
// vmaddfp d, a, b, c as the generated code computes it: add(mul(a, b), c).
inline V MulAdd(V a, V b, V c) { return simde_mm_add_ps(simde_mm_mul_ps(a, b), c); }

struct Plane {
  V plane;
  V sign;
};

struct Consts {
  VI mask;
  VI one;
  V min_start;
  V w;
  V keep;
  float outside;
};

struct Native {
  PPCContext& ctx;
  uint8_t* base;
  uint32_t world;
  uint32_t array_a;
  uint32_t array_b;
  Consts k;
  const occl::Context* occlusion = nullptr;  // view 0's cull with a usable map
};

// Occlusion test of an item or node box; counts the hidden items.
inline bool OccludedItem(const Native& n, uint32_t box) {
  if (n.occlusion && occl::Hidden(*n.occlusion, n.base, box)) {
    occl::g_hidden.fetch_add(1, std::memory_order_relaxed);
    return true;
  }
  return false;
}

inline void PrefetchItem(const uint8_t* base, uint32_t box, uint32_t visible) {
  __builtin_prefetch(base + box);
  __builtin_prefetch(base + box + 27);
  __builtin_prefetch(base + visible);
}

// Step 3: every item of both lists visible (with occlusion: every item not hidden).
void MarkAll(Native& n, uint32_t node) {
  uint8_t* base = n.base;
  const uint32_t count_a = Read16(base, node + 30);
  if (count_a) {
    const uint32_t list = Read32(base, node + 32);
    const uint32_t boxes = n.occlusion ? Read32(base, n.world + 76) : 0;
    for (uint32_t i = 0; i < count_a; ++i) {
      const uint32_t index = Read16(base, list + 2 * i);
      if (!n.occlusion || (base[n.array_a + index] == 0 && !OccludedItem(n, boxes + index * 36))) {
        base[n.array_a + index] = 1;
      }
    }
  }
  const uint32_t count_b = Read16(base, node + 26);
  if (count_b) {
    const uint32_t list = Read32(base, n.world + 72) + uint32_t(Read16(base, node + 28)) * 2;
    const uint32_t boxes = n.occlusion ? Read32(base, n.world + 84) : 0;
    for (uint32_t i = 0; i < count_b; ++i) {
      const uint32_t index = Read16(base, list + 2 * i);
      if (!n.occlusion || (base[n.array_b + index] == 0 && !OccludedItem(n, boxes + index * 32))) {
        base[n.array_b + index] = 1;
      }
    }
  }
}

// One item of a leaf (step 5).
inline void Item(Native& n, uint32_t box, uint32_t array, uint32_t index, const Plane* planes, uint32_t count) {
  uint8_t* base = n.base;
  if (base[array + index] != 0) {
    return;
  }
  const V mid = simde_mm_castsi128_ps(simde_mm_and_si128(LoadUnaligned(base, box), n.k.mask));        // v40
  const V half = simde_mm_castsi128_ps(simde_mm_and_si128(LoadUnaligned(base, box + 12), n.k.mask));  // v13
  n.ctx.fpscr.enableFlushMode();
  const V mid1 = simde_mm_add_ps(mid, n.k.w);  // v12
  V minimum = n.k.min_start;
  for (uint32_t i = 0; i < count; ++i) {
    const V corner = MulAdd(half, planes[i].sign, mid1);
    minimum = simde_mm_min_ps(minimum, simde_mm_dp_ps(planes[i].plane, corner, 0xFF));
  }
  if (Element0(simde_mm_castps_si128(simde_mm_cmpgt_ps(minimum, n.k.keep))) != 0 && !OccludedItem(n, box)) {
    base[array + index] = 1;
  }
}

// One node (the game function's body); returns the r3 the game's leaves.
uint32_t Cull(Native& n, uint32_t node, const Plane* planes, uint32_t count) {
  uint8_t* base = n.base;
  PPCContext& ctx = n.ctx;
  // Step 1: the planes.
  const VI mid_raw = simde_mm_and_si128(LoadUnaligned(base, node), n.k.mask);        // v54
  const VI half_raw = simde_mm_and_si128(LoadUnaligned(base, node + 12), n.k.mask);  // v11
  const VI sign_bit = simde_mm_set1_epi32(int32_t(0x80000000u));                     // v55
  const V half = simde_mm_castsi128_ps(half_raw);
  const V neg_half = simde_mm_castsi128_ps(simde_mm_xor_si128(half_raw, sign_bit));  // v10
  ctx.fpscr.enableFlushMode();
  const V mid1 = simde_mm_add_ps(simde_mm_castsi128_ps(mid_raw), n.k.w);  // v13
  Plane kept[kMaxPlanes];
  uint32_t kept_count = 0;
  V minimum = n.k.min_start;
  for (uint32_t i = 0; i < count; ++i) {
    const V lo = simde_mm_dp_ps(planes[i].plane, MulAdd(neg_half, planes[i].sign, mid1), 0xFF);  // v52
    const V hi = simde_mm_dp_ps(planes[i].plane, MulAdd(half, planes[i].sign, mid1), 0xFF);      // v51
    if (kept_count >= kMaxPlanes) [[unlikely]] {
      return UINT32_MAX;  // only if kConstOne were not 1: give up, the game's function runs
    }
    kept[kept_count] = planes[i];  // stored at the kept count; kept only if the word below is not 0
    const VI cuts = simde_mm_and_si128(simde_mm_castps_si128(simde_mm_cmpgt_ps(n.k.keep, lo)), n.k.one);
    minimum = simde_mm_min_ps(minimum, hi);
    kept_count += Element0(cuts);
  }
  if (kept_count > kMaxPlanes) [[unlikely]] {
    return UINT32_MAX;
  }
  ctx.fpscr.disableFlushMode();
  if (!(double(Element0F(minimum)) > double(n.k.outside))) {
    return node;  // outside
  }
  if (n.occlusion && occl::Hidden(*n.occlusion, base, node)) {
    occl::g_nodes_hidden.fetch_add(1, std::memory_order_relaxed);
    return node;  // hidden as a whole: nothing below is marked (r3 as when outside; only checked calls compare it)
  }
  if (kept_count == 0) {
    MarkAll(n, node);  // step 3
    return node;
  }
  const uint32_t children = Read16(base, node + 24);
  if (children != 0) {  // step 4
    uint32_t child = node + Read32(base, node + 36);
    uint32_t r3 = node;
    for (uint32_t i = 0; i < children; ++i, child += 40) {
      r3 = Cull(n, child, kept, kept_count);
      if (r3 == UINT32_MAX) [[unlikely]] {
        return r3;
      }
    }
    return r3;
  }
  // Step 5: the items of the leaf.
  const uint32_t count_a = Read16(base, node + 30);
  if (count_a) {
    const uint32_t boxes = Read32(base, n.world + 76);
    const uint32_t list = Read32(base, node + 32);
    for (uint32_t i = 0; i < count_a && i < kPrefetchAhead; ++i) {
      const uint32_t index = Read16(base, list + 2 * i);
      PrefetchItem(base, boxes + index * 36, n.array_a + index);
    }
    for (uint32_t i = 0; i < count_a; ++i) {
      if (i + kPrefetchAhead < count_a) {
        const uint32_t ahead = Read16(base, list + 2 * (i + kPrefetchAhead));
        PrefetchItem(base, boxes + ahead * 36, n.array_a + ahead);
      }
      const uint32_t index = Read16(base, list + 2 * i);
      Item(n, boxes + index * 36, n.array_a, index, kept, kept_count);
    }
  }
  const uint32_t count_b = Read16(base, node + 26);
  if (count_b == 0) {
    return node;
  }
  const uint32_t list = Read32(base, n.world + 72) + uint32_t(Read16(base, node + 28)) * 2;
  const uint32_t boxes = Read32(base, n.world + 84);
  for (uint32_t i = 0; i < count_b && i < kPrefetchAhead; ++i) {
    const uint32_t index = Read16(base, list + 2 * i);
    PrefetchItem(base, boxes + index * 32, n.array_b + index);
  }
  for (uint32_t i = 0; i < count_b; ++i) {
    if (i + kPrefetchAhead < count_b) {
      const uint32_t ahead = Read16(base, list + 2 * (i + kPrefetchAhead));
      PrefetchItem(base, boxes + ahead * 32, n.array_b + ahead);
    }
    const uint32_t index = Read16(base, list + 2 * i);
    Item(n, boxes + index * 32, n.array_b, index, kept, kept_count);
  }
  return n.array_b;  // lwzx r3,r7,r8
}

// The whole function natively; false when it must give up (the game's function then runs).
bool NativeTop(PPCContext& ctx, uint8_t* base) {
  const uint32_t planes_at = ctx.r4.u32;
  const uint32_t count = Read32(base, planes_at + 64);
  if (count > kMaxPlanes) {
    return false;
  }
  const uint32_t block = Read32(base, ctx.r13.u32);
  Native n{ctx, base, Read32(base, kWorld), Read32(base, block + kArrayA), Read32(base, block + kArrayB), {}};
  if (!t_no_occlusion) {
    const occl::Context& c = occl::Current();
    if (c.active && c.array_a == n.array_a) {
      n.occlusion = &c;
    }
  }
  n.k.mask = LoadAligned(base, kConstMask);
  n.k.one = LoadAligned(base, kConstOne);
  n.k.min_start = simde_mm_castsi128_ps(LoadAligned(base, kConstMin));
  n.k.w = simde_mm_castsi128_ps(LoadAligned(base, kConstW));
  n.k.keep = simde_mm_castsi128_ps(LoadAligned(base, kConstKeep));
  const uint32_t outside = Read32(base, kOutside);
  std::memcpy(&n.k.outside, &outside, 4);
  Plane planes[kMaxPlanes];
  for (uint32_t i = 0; i < count; ++i) {
    const uint32_t p = Read32(base, planes_at + 4 * i);
    planes[i].plane = simde_mm_castsi128_ps(LoadAligned(base, p));
    planes[i].sign = simde_mm_castsi128_ps(LoadAligned(base, p + 16));
  }
  const uint32_t r3 = Cull(n, ctx.r3.u32, planes, count);
  if (r3 == UINT32_MAX) [[unlikely]] {
    return false;  // nothing written that the game's run would not write the same
  }
  ctx.r3.u64 = r3;
  return true;
}

void Report() {
  const int64_t now = std::chrono::duration_cast<std::chrono::milliseconds>(Clock::now().time_since_epoch()).count();
  int64_t last = g_last_report.load(std::memory_order_relaxed);
  if (last != 0 && now - last < 10000) {
    return;
  }
  if (!g_last_report.compare_exchange_strong(last, now, std::memory_order_relaxed) || last == 0) {
    return;
  }
  const uint64_t n = g_timed.load(std::memory_order_relaxed);
  const double us_original = n ? double(g_ns_original.load(std::memory_order_relaxed)) / double(n) / 1e3 : 0.0;
  const double us_native = n ? double(g_ns_native.load(std::memory_order_relaxed)) / double(n) / 1e3 : 0.0;
  const int phase = g_phase.load(std::memory_order_relaxed);
  REXLOG_INFO("[native_cull] top-level calls {} ({} checked, all identical so far), phase {}; per checked call "
              "{:.2f} us the game's, {:.2f} us native ({:.1f}x)",
              g_calls.load(std::memory_order_relaxed), g_checked.load(std::memory_order_relaxed),
              phase == 0 ? "checking" : phase == 1 ? "native" : "OFF", us_original, us_native,
              us_native > 0 ? us_original / us_native : 0.0);
#if defined(MW2_CAMPAIGN) && MW2_CAMPAIGN
  occl::Report();
#endif
}

void RunOriginal(PPCContext& ctx, uint8_t* base) {
  t_mode = kOriginal;
  MW2_CULL_GAME(ctx, base);
  t_mode = kNone;
}

// One checked top-level call (see the header comment).
void Checked(PPCContext& ctx, uint8_t* base) {
  std::lock_guard lock(g_check_mutex);
  if (g_scratch == 0) {
    g_scratch = rex::Runtime::instance()->memory()->SystemHeapAlloc(2 * kArrayBytes);
    if (g_scratch == 0) {
      REXLOG_ERROR("[native_cull] no guest memory for the check arrays: the native version is off");
      g_phase.store(2, std::memory_order_relaxed);
      RunOriginal(ctx, base);
      return;
    }
  }
  const uint32_t block = Read32(base, ctx.r13.u32);
  const uint32_t real_a = Read32(base, block + kArrayA);
  const uint32_t real_b = Read32(base, block + kArrayB);
  const PPCContext input = ctx;
  std::memset(base + g_scratch, 0, 2 * kArrayBytes);
  Write32(base, block + kArrayA, g_scratch);
  Write32(base, block + kArrayB, g_scratch + kArrayBytes);
  const auto t0 = Clock::now();
  RunOriginal(ctx, base);
  const uint64_t ns_original = NsSince(t0);
  const uint32_t r3_original = ctx.r3.u32;
  static std::vector<uint8_t> marks_original;  // under g_check_mutex
  marks_original.assign(base + g_scratch, base + g_scratch + 2 * kArrayBytes);
  ctx = input;
  ctx.fpscr.setcsr(ctx.fpscr.csr);
  std::memset(base + g_scratch, 0, 2 * kArrayBytes);
  const auto t1 = Clock::now();
  t_no_occlusion = true;  // compared with the game's frustum-only result
  const bool native = NativeTop(ctx, base);
  t_no_occlusion = false;
  const uint64_t ns_native = NsSince(t1);
  const uint32_t r3_native = ctx.r3.u32;
  Write32(base, block + kArrayA, real_a);
  Write32(base, block + kArrayB, real_b);
  if (native) {
    // r3 after step 5 is the B array pointer: the scratch one in both runs here.
    const bool same = r3_native == r3_original &&
                      std::memcmp(marks_original.data(), base + g_scratch, 2 * kArrayBytes) == 0;
    if (!same) {
      g_phase.store(2, std::memory_order_relaxed);
      uint32_t at = 0;
      while (at < 2 * kArrayBytes && marks_original[at] == base[g_scratch + at]) {
        ++at;
      }
      REXLOG_ERROR("[native_cull] MISMATCH after {} checked calls: {} (r3 game {:08X} native {:08X}; array byte {} "
                   "of {}: game {} native {}); node {:08X} planes {:08X}. The native version is off for the session",
                   g_checked.load(std::memory_order_relaxed),
                   r3_native != r3_original ? "r3 differs" : "the visible items differ", r3_original, r3_native, at,
                   2 * kArrayBytes, at < 2 * kArrayBytes ? marks_original[at] : 0,
                   at < 2 * kArrayBytes ? base[g_scratch + at] : 0, input.r3.u32, input.r4.u32);
    } else {
      g_ns_original.fetch_add(ns_original, std::memory_order_relaxed);
      g_ns_native.fetch_add(ns_native, std::memory_order_relaxed);
      g_timed.fetch_add(1, std::memory_order_relaxed);
      const uint64_t n = g_checked.fetch_add(1, std::memory_order_relaxed) + 1;
      int expected = 0;
      if (n >= kChecked && g_phase.compare_exchange_strong(expected, 1)) {
        REXLOG_INFO("[native_cull] {} checked calls identical: the native version runs alone now (1 in {} still "
                    "checked)",
                    n, kCheckEvery);
      }
    }
  }
  // For real: the game's function on the view's arrays.
  ctx = input;
  ctx.fpscr.setcsr(ctx.fpscr.csr);
  RunOriginal(ctx, base);
}

}  // namespace

REX_HOOK_RAW(MW2_CULL_FN) {
  if (t_mode == kOriginal) {  // recursion inside a game run
    MW2_CULL_GAME(ctx, base);
    return;
  }
  static const bool on = REXCVAR_GET(mw2mp_native_cull);
  const int phase = g_phase.load(std::memory_order_relaxed);
  if (!on || phase == 2) {
    MW2_CULL_GAME(ctx, base);
    return;
  }
  const uint64_t call = g_calls.fetch_add(1, std::memory_order_relaxed);
  if (phase == 1 && call % kCheckEvery != 0) {
    if (!NativeTop(ctx, base)) {
      RunOriginal(ctx, base);
    }
  } else {
    Checked(ctx, base);
  }
  if ((call & 1023) == 0) {
    Report();
  }
}

#if defined(MW2_CAMPAIGN) && MW2_CAMPAIGN
REX_EXTERN(__imp__sub_8238A288);
// The scene function, once per view and frame: view 0's occlusion context before the game queues its culls.
REX_HOOK_RAW(sub_8238A288) {
  static const bool cull_on = REXCVAR_GET(mw2mp_native_cull);
  occl::BeforeScene(base, ctx.r3.u32, ctx.r5.u32, cull_on ? Read32(base, kWorld) : 0,
                    cull_on && g_phase.load(std::memory_order_relaxed) == 1);
  __imp__sub_8238A288(ctx, base);
}
#endif

namespace mw2mp::occlusion {

namespace {
inline bool Near(uint32_t bits, float value) {
  const float f = std::bit_cast<float>(bits);
  return std::fabs(f - value) <= 1e-5f * std::max(1.0f, std::fabs(value));
}
// The view's matrix at vertex shader constant c[r]: as columns (c[r + k] = column k, the dp4 form) or rows, with row 3
// absolute or camera-relative (positions minus the origin).
bool MatrixAt(const uint32_t* c, const occl::View& v, const float* relative) {
  bool columns = true, rows = true;
  for (uint32_t k = 0; k < 4 && (columns || rows); ++k) {
    for (uint32_t i = 0; i < 3; ++i) {
      columns = columns && Near(c[k * 4 + i], v.vp[i * 4 + k]);
      rows = rows && Near(c[i * 4 + k], v.vp[i * 4 + k]);
    }
  }
  if (columns) {
    bool absolute = true, camera = true;
    for (uint32_t k = 0; k < 4; ++k) {
      absolute = absolute && Near(c[k * 4 + 3], v.vp[12 + k]);
      camera = camera && Near(c[k * 4 + 3], relative[k]);
    }
    if (absolute || camera) {
      return true;
    }
  }
  if (rows) {
    bool absolute = true, camera = true;
    for (uint32_t k = 0; k < 4; ++k) {
      absolute = absolute && Near(c[12 + k], v.vp[12 + k]);
      camera = camera && Near(c[12 + k], relative[k]);
    }
    return absolute || camera;
  }
  return false;
}
uint32_t g_far_keys[occl::kMaxWidth * occl::kMaxHeight];   // Publish's (ring thread)
uint32_t g_near_keys[occl::kMaxWidth * occl::kMaxHeight];
}  // namespace

bool MatchFrame(const uint32_t* vs_constants, uint32_t& view_sequence) {
  using namespace occl;
  if (!vs_constants || !REXCVAR_GET(mw2mp_occlusion_cull) || g_split.load(std::memory_order_relaxed) != 0 ||
      g_phase.load(std::memory_order_relaxed) != 1) {
    return false;
  }
  const uint32_t latest = g_latest_view.load(std::memory_order_acquire);
  if (!latest) {
    return false;  // no main view captured (multiplayer, or before a level)
  }
  View views[kHistory];
  uint32_t count = 0;
  {
    std::lock_guard lock(g_views_mutex);
    for (uint32_t s = latest; s && latest - s < kHistory; --s) {
      const View& v = g_views[s % kHistory];
      if (v.sequence == s && v.usable) {
        views[count++] = v;
      }
    }
  }
  for (uint32_t i = 0; i < count; ++i) {  // newest first
    const View& v = views[i];
    float relative[4];
    for (uint32_t k = 0; k < 4; ++k) {
      relative[k] = v.origin[0] * v.vp[k] + v.origin[1] * v.vp[4 + k] + v.origin[2] * v.vp[8 + k] + v.vp[12 + k];
    }
    for (uint32_t r = 0; r + 4 <= 256; ++r) {
      if (Near(vs_constants[r * 4], v.vp[0]) && MatrixAt(vs_constants + r * 4, v, relative)) {
        view_sequence = v.sequence;
        return true;
      }
    }
  }
  g_no_match.fetch_add(1, std::memory_order_relaxed);
  return false;
}

void Publish(const void* texels, uint32_t width, uint32_t height, uint32_t row_bytes, bool float32,
             uint32_t view_sequence) {
  using namespace occl;
  View v;
  {
    std::lock_guard lock(g_views_mutex);
    const View& s = g_views[view_sequence % kHistory];
    if (s.sequence != view_sequence) {
      return;  // overwritten: too old
    }
    v = s;
  }
  {
    std::lock_guard lock(g_map_mutex);
    if (g_latest.sequence >= view_sequence) {
      return;  // a newer map is already out
    }
  }
  const uint32_t mw = (width + kTile - 1) / kTile, mh = (height + kTile - 1) / kTile;
  if (!v.usable || !texels || !mw || !mh || mw > kMaxWidth || mh > kMaxHeight) {
    return;
  }
  Map& m = g_staging;
  uint32_t offset = 0;
  for (uint32_t l = 0; l < kLevels; ++l) {
    m.width[l] = l ? (m.width[l - 1] + 1) / 2 : mw;
    m.height[l] = l ? (m.height[l - 1] + 1) / 2 : mh;
    m.offset[l] = offset;
    offset += m.width[l] * m.height[l];
  }
  m.texels = offset;
  // Keys in the format's integer order turned so that larger = farther; texels nearer than kIgnoreNear count as the
  // farthest (no occluder there). Float32 depth in [0, 1] orders like its bits.
  const uint32_t max_key = float32 ? 0x3F800000u : 0xFFFFFFu;
  const auto raw_of_z = [&](float z) -> uint32_t {
    z = std::clamp(z, 0.0f, 1.0f);
    return float32 ? std::bit_cast<uint32_t>(z) : uint32_t(z * 16777215.0f + 0.5f);
  };
  const auto z_of_key = [&](uint32_t key) -> float {
    const uint32_t raw = v.reversed ? max_key - key : key;
    return float32 ? std::bit_cast<float>(raw) : float(raw) * (1.0f / 16777215.0f);
  };
  const uint32_t raw_ignore = raw_of_z(DepthAt(v, kIgnoreNear));
  const uint32_t key_ignore = v.reversed ? max_key - raw_ignore : raw_ignore;
  std::fill(g_far_keys, g_far_keys + mw * mh, 0u);
  std::fill(g_near_keys, g_near_keys + mw * mh, max_key);
  for (uint32_t y = 0; y < height; ++y) {
    const uint32_t* row = reinterpret_cast<const uint32_t*>(static_cast<const uint8_t*>(texels) + size_t(y) * row_bytes);
    uint32_t* far_row = g_far_keys + (y / kTile) * mw;
    uint32_t* near_row = g_near_keys + (y / kTile) * mw;
    for (uint32_t x = 0; x < width; ++x) {
      uint32_t raw = float32 ? row[x] : (row[x] & 0xFFFFFFu);
      raw = std::min(raw, max_key);  // float: above 1 or negative (sign bit) = the farthest
      uint32_t key = v.reversed ? max_key - raw : raw;
      key = key < key_ignore ? max_key : key;
      far_row[x / kTile] = std::max(far_row[x / kTile], key);
      near_row[x / kTile] = std::min(near_row[x / kTile], key);
    }
  }
  for (uint32_t t = 0; t < mw * mh; ++t) {
    m.far[t] = g_far_keys[t] >= max_key ? kInfinity : DistanceAt(v, z_of_key(g_far_keys[t]));
    m.near[t] = g_near_keys[t] >= max_key ? kInfinity : DistanceAt(v, z_of_key(g_near_keys[t]));
  }
  for (uint32_t l = 1; l < kLevels; ++l) {
    const uint32_t pw = m.width[l - 1], ph = m.height[l - 1];
    for (uint32_t y = 0; y < m.height[l]; ++y) {
      for (uint32_t x = 0; x < m.width[l]; ++x) {
        float far = 0.0f, near = kInfinity;
        for (uint32_t j = 0; j < 2; ++j) {
          for (uint32_t i = 0; i < 2; ++i) {
            const uint32_t px = std::min(2 * x + i, pw - 1), py = std::min(2 * y + j, ph - 1);
            far = std::max(far, m.far[m.offset[l - 1] + py * pw + px]);
            near = std::min(near, m.near[m.offset[l - 1] + py * pw + px]);
          }
        }
        m.far[m.offset[l] + y * m.width[l] + x] = far;
        m.near[m.offset[l] + y * m.width[l] + x] = near;
      }
    }
  }
  m.view = v;
  m.sequence = view_sequence;
  {
    std::lock_guard lock(g_map_mutex);
    g_latest.sequence = m.sequence;
    g_latest.view = m.view;
    std::copy(std::begin(m.width), std::end(m.width), std::begin(g_latest.width));
    std::copy(std::begin(m.height), std::end(m.height), std::begin(g_latest.height));
    std::copy(std::begin(m.offset), std::end(m.offset), std::begin(g_latest.offset));
    g_latest.texels = m.texels;
    std::memcpy(g_latest.far, m.far, sizeof(float) * m.texels);
    std::memcpy(g_latest.near, m.near, sizeof(float) * m.texels);
  }
  g_maps.fetch_add(1, std::memory_order_relaxed);
  if (!g_logged_map) {
    g_logged_map = true;
    REXLOG_INFO("[occlusion] first depth map: {}x{} tiles of a {}x{} {} depth (view {})", mw, mh, width, height,
                float32 ? "float" : "D24", view_sequence);
  }
}

}  // namespace mw2mp::occlusion
