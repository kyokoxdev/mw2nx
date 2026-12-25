// Occlusion culling of the campaign's main view from the last finished frame's depth (mw2mp_occlusion_cull).
// The ring (native/render/mw2mp_native_targets.cpp) copies the scene depth once a frame and hands it here when the GPU
// is done with it; the native bounds-tree cull (mw2mp_native_cull.cpp, where this lives) then leaves a static model or
// world surface unmarked when its box lies behind that depth. See the comment there.

#pragma once

#include <cstdint>

namespace mw2mp::occlusion {

// Ring thread, at a whole resolve of a scene-sized depth target: whether to copy it (on, campaign, not split screen),
// and which captured main view the frame was drawn with, found by its view-projection matrix among the vertex shader
// constants (256 x 4 words, host order). false: no copy this frame.
bool MatchFrame(const uint32_t* vs_constants, uint32_t& view_sequence);

// Ring thread, the GPU done with that copy: depth texels (D24 in the low 24 bits of each word, or float32), row pitch
// in bytes. Reduced to that view's occlusion map, which the next frames' culls test against.
void Publish(const void* texels, uint32_t width, uint32_t height, uint32_t row_bytes, bool float32,
             uint32_t view_sequence);

}  // namespace mw2mp::occlusion
