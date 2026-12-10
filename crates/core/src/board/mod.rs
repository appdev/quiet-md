//! 画板: a whiteboard ported from Excalidraw (MIT,
//! github.com/excalidraw/excalidraw @ 3a317b55f508815d10a4c12acca99df30f026521).
//! Model, geometry, editing algorithms and history live here, free of GPUI;
//! tools, rendering and chrome live in the app's `board` module. Each file
//! names the upstream file it ports. See docs/design/whiteboard-excalidraw.md.

pub mod actions;
pub mod align;
pub mod arrow_text;
pub mod clipboard;
pub mod crop;
pub mod drag;
pub mod duplicate;
pub mod eraser;
pub mod flowchart;
pub mod frame;
pub mod groups;
pub mod linear;
pub mod lasso;
pub mod list_marker;
pub mod resize;
pub mod selection;
pub mod snapping;
pub mod text_edit;
pub mod transform;
pub mod zindex;

pub use fdl_document::board::{
    app_state, binding, bounds, collision, color, consts, deconstruct, display, elbow, encode, export_svg, font_subset, fractional_index, freehand, handles, heading, history,
    image, json, math, mutate, new_element, random, restore, rough, scene, shape, size_helpers, sticky, text, text_measure, text_wrapping, types, utils, viewport,
};
