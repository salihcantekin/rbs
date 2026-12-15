//! The filter type contract: schema, values, passes and uniforms (spec
//! `video-filters.md`, "Filter types" and "Values").

use std::sync::Arc;

use rbs_gpu::node::GpuRuntime;
use rbs_graph::node::NodeTypeId;
use rbs_graph::runtime::Node;
use rbs_graph::runtime::param::ParamSender;

use crate::pointer::{EffectState, Effects, Needs, PointerView};
pub use rbs_params::{
    Field, FieldKind, Options, ParamError, Schema, Text, Value, Values, color_text, parse_color,
};

/// Most fields a video filter type may have (the shared schema allows
/// [`rbs_params::MAX_FIELDS`]).
pub const MAX_FIELDS: usize = 8;
/// Most passes a filter type may have.
pub const MAX_PASSES: usize = 4;
/// `vec4<f32>` entries in one pass's uniform block; the last one is the node's.
pub const UNIFORM_VECS: usize = 16;

/// A filter: its schema, its shaders and how its values become uniforms.
///
/// Implementations are pure descriptions; [`crate::FilterNode`] runs any of them. A
/// plugin filter or a test double implements this trait and the node, the binder and
/// the application do not change (ADR-0062 decision 1).
pub trait FilterType: Send + Sync + 'static {
    /// `org.rbs.filter.<name>` for built-in types; well-formed.
    fn type_id(&self) -> NodeTypeId;
    /// English display name, for example "Colour correction". Borrowed from the type,
    /// like the fields and passes: a type read at run time owns them.
    fn name(&self) -> &str;
    /// The settings schema, in display order; at most [`MAX_FIELDS`].
    fn fields(&self) -> &[Field];
    /// The passes, in order: 1 to [`MAX_PASSES`]. The first samples
    /// [`PassSource::Input`]; the last targets [`Scale::Full`].
    fn passes(&self) -> &[Pass];
    /// The target of pass `pass` for `values`, for a type whose working size depends on
    /// its settings (blur works at quarter size for a large radius). The node ignores it
    /// for the last pass, which always targets the input's size. Pure: no I/O, no
    /// allocation; called on the render thread when the values or the size change.
    /// Default: the pass's own [`Pass::target`].
    fn target(&self, values: &Values, pass: usize) -> Scale {
        let _ = values;
        self.passes().get(pass).map_or(Scale::Full, |p| p.target)
    }
    /// Fills one uniform block per pass (`out.len() == passes().len()`) from validated
    /// `values` and the input's size in pixels. Entries `0..15` are the type's; the
    /// node writes entry 15. Pure: no I/O, no allocation; called on the render thread
    /// when the values or the size change.
    fn uniforms(&self, values: &Values, input: [u32; 2], out: &mut [Uniforms]);
    /// Host services the type uses (spec "Host service: pointer"). Default: none.
    fn needs(&self) -> Needs {
        Needs::NONE
    }
    /// Pointer types: the live effects of this tick into `out` (at most
    /// [`crate::pointer::MAX_EFFECTS`]). Pure: no I/O, no allocation; called on the
    /// render thread every tick while Active. Default: none.
    fn effects(&self, values: &Values, view: &PointerView<'_>, out: &mut Effects) {
        let _ = (values, view, out);
    }
    /// Like [`FilterType::effects`] for a type that keeps motion between ticks (ADR-0202
    /// decision 4a): `state` is owned by the node and zeroed in `prepare` and `cool`;
    /// `view.dt` is the step. The default ignores the state and calls `effects`.
    fn effects_with_state(
        &self,
        values: &Values,
        view: &PointerView<'_>,
        state: &mut EffectState,
        out: &mut Effects,
    ) {
        let _ = state;
        self.effects(values, view, out);
    }
    /// Whether the type moves or scales the picture's pixels (Pointer zoom), so the
    /// pointer filters that draw on the picture go before it (spec rule 6). Default no.
    fn moves_pixels(&self) -> bool {
        false
    }
    /// A type that is not run by the generic pass node (background removal, ADR-0179)
    /// builds its own node here, for a source whose picture is `size` when known.
    /// `None` (the default) means the generic [`crate::FilterNode`]. Control thread.
    fn custom_node(&self, values: Values, size: Option<[u32; 2]>) -> Option<CustomNode> {
        let _ = (values, size);
        None
    }
}

/// A filter type's own node, with the value channel and statistics the studio keeps.
/// Built with [`CustomNode::new`], so fields can be added later.
#[non_exhaustive]
pub struct CustomNode {
    /// The node, ready to be adopted on the render partition.
    pub node: Box<dyn Node<GpuRuntime>>,
    /// Replaces the node's values while it runs.
    pub values: ParamSender<Values>,
    /// What the node shares with the control thread.
    pub stats: Arc<crate::FilterStats>,
    /// Set by the host before the apply in which the filter was turned on while its
    /// source was on screen (`BindReport::turned_on_filters`); the node takes it when it
    /// joins the schedule. `None`: the type does not care (ADR-0199).
    pub turned_on: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl CustomNode {
    /// A node with its value channel and statistics, without a turned-on flag.
    pub fn new(
        node: Box<dyn Node<GpuRuntime>>,
        values: ParamSender<Values>,
        stats: Arc<crate::FilterStats>,
    ) -> Self {
        Self {
            node,
            values,
            stats,
            turned_on: None,
        }
    }

    /// With the flag the host sets on a turn-on edge (ADR-0199).
    #[must_use]
    pub fn with_turned_on(mut self, flag: Arc<std::sync::atomic::AtomicBool>) -> Self {
        self.turned_on = Some(flag);
        self
    }
}

/// A type borrowed for the whole session (a `static`, or an entry of the session's
/// registry) used where an owned type is wanted: `Arc::new(entry)`.
impl FilterType for &'static dyn FilterType {
    fn type_id(&self) -> NodeTypeId {
        (**self).type_id()
    }
    fn name(&self) -> &str {
        (**self).name()
    }
    fn fields(&self) -> &[Field] {
        (**self).fields()
    }
    fn passes(&self) -> &[Pass] {
        (**self).passes()
    }
    fn target(&self, values: &Values, pass: usize) -> Scale {
        (**self).target(values, pass)
    }
    fn uniforms(&self, values: &Values, input: [u32; 2], out: &mut [Uniforms]) {
        (**self).uniforms(values, input, out);
    }
    fn needs(&self) -> Needs {
        (**self).needs()
    }
    fn effects(&self, values: &Values, view: &PointerView<'_>, out: &mut Effects) {
        (**self).effects(values, view, out);
    }
    fn effects_with_state(
        &self,
        values: &Values,
        view: &PointerView<'_>,
        state: &mut EffectState,
        out: &mut Effects,
    ) {
        (**self).effects_with_state(values, view, state, out);
    }
    fn moves_pixels(&self) -> bool {
        (**self).moves_pixels()
    }
    fn custom_node(&self, values: Values, size: Option<[u32; 2]>) -> Option<CustomNode> {
        (**self).custom_node(values, size)
    }
}

/// Size of a pass's target relative to the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scale {
    /// The input's size.
    Full,
    /// Half the input's size, each side rounded up.
    Half,
    /// A quarter of the input's size, each side rounded up.
    Quarter,
}

impl Scale {
    /// The target size for an input of `input` pixels.
    pub fn of(self, input: [u32; 2]) -> [u32; 2] {
        match self {
            Scale::Full => input,
            Scale::Half => [input[0].div_ceil(2).max(1), input[1].div_ceil(2).max(1)],
            Scale::Quarter => [input[0].div_ceil(4).max(1), input[1].div_ceil(4).max(1)],
        }
    }
}

/// What a pass samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassSource {
    /// The node's input frame.
    Input,
    /// The previous pass's target.
    Previous,
}

/// One full-target draw of a filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass {
    /// WGSL defining `@fragment fn fs_main(in: FilterIn) -> @location(0) vec4<f32>`
    /// with the prelude's bindings ([`crate::PRELUDE`]). Borrowed for a compiled-in
    /// type, owned for one read at run time.
    pub shader: Text,
    /// Size of the target.
    pub target: Scale,
    /// What it samples.
    pub source: PassSource,
}

/// One pass's uniform block: 16 `vec4<f32>` (256 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Uniforms(pub [[f32; 4]; UNIFORM_VECS]);

impl Default for Uniforms {
    fn default() -> Self {
        Self([[0.0; 4]; UNIFORM_VECS])
    }
}

/// A filter type's schema is its field list, so [`Values`] works on it directly.
impl Schema for dyn FilterType {
    fn fields(&self) -> &[Field] {
        FilterType::fields(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_scale_rounds_up() {
        assert_eq!(Scale::Half.of([1921, 1081]), [961, 541]);
        assert_eq!(Scale::Half.of([1, 1]), [1, 1]);
        assert_eq!(Scale::Full.of([7, 3]), [7, 3]);
        assert_eq!(Scale::Quarter.of([1921, 1080]), [481, 270]);
        assert_eq!(Scale::Quarter.of([3, 1]), [1, 1]);
    }
}
