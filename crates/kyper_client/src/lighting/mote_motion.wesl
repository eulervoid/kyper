// Main pass of `MoteMotionMaterial` (`mote_motion.rs`): nothing, the motes' glow material
// draws them.
@fragment
fn fragment() -> @location(0) vec4<f32> {
    discard;
    return vec4(0.0);
}
