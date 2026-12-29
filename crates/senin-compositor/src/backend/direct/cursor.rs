use crate::{geometry::Point, render::Image};

#[derive(Clone)]
pub(super) struct Cursor {
    pub image: Image,
    pub hotspot: Point,
}
