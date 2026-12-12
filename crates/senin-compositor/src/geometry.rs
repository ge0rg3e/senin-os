use std::ops::{Add, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Point<T = i32> {
    pub x: T,
    pub y: T,
}

impl<T> From<(T, T)> for Point<T> {
    fn from((x, y): (T, T)) -> Self {
        Self { x, y }
    }
}

impl<T: Add<Output = T>> Add for Point<T> {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        (self.x + rhs.x, self.y + rhs.y).into()
    }
}

impl<T: Sub<Output = T>> Sub for Point<T> {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        (self.x - rhs.x, self.y - rhs.y).into()
    }
}

impl Point {
    pub fn to_f64(self) -> Point<f64> {
        (f64::from(self.x), f64::from(self.y)).into()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Size<T = i32> {
    pub w: T,
    pub h: T,
}

impl<T> From<(T, T)> for Size<T> {
    fn from((w, h): (T, T)) -> Self {
        Self { w, h }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rectangle<T = i32> {
    pub loc: Point<T>,
    pub size: Size<T>,
}

impl<T: Default> Rectangle<T> {
    pub fn from_size(size: Size<T>) -> Self {
        Self::new(Point::default(), size)
    }
}

impl Rectangle {
    pub fn map_output(self, from: Size, to: Size) -> Self {
        let x = |n: i32| (n * to.w).div_euclid(from.w);
        let y = |n: i32| (n * to.h).div_euclid(from.h);
        let (left, top) = (x(self.loc.x), y(self.loc.y));
        Self::new(
            (left, top).into(),
            (
                x(self.loc.x + self.size.w) - left,
                y(self.loc.y + self.size.h) - top,
            )
                .into(),
        )
    }
}

impl<T> Rectangle<T> {
    pub fn new(loc: Point<T>, size: Size<T>) -> Self {
        Self { loc, size }
    }
}

impl<T: Copy + PartialOrd + Add<Output = T>> Rectangle<T> {
    pub fn contains(self, point: impl Into<Point<T>>) -> bool {
        let point = point.into();
        point.x >= self.loc.x
            && point.y >= self.loc.y
            && point.x < self.loc.x + self.size.w
            && point.y < self.loc.y + self.size.h
    }
}

impl Rectangle {
    pub fn intersection(self, other: Self) -> Option<Self> {
        let left = self.loc.x.max(other.loc.x);
        let right = (self.loc.x + self.size.w).min(other.loc.x + other.size.w);
        let top = self.loc.y.max(other.loc.y);
        let bottom = (self.loc.y + self.size.h).min(other.loc.y + other.size.h);
        (left < right && top < bottom)
            .then(|| Self::new((left, top).into(), (right - left, bottom - top).into()))
    }

    pub fn union(self, other: Self) -> Self {
        let left = self.loc.x.min(other.loc.x);
        let right = (self.loc.x + self.size.w).max(other.loc.x + other.size.w);
        let top = self.loc.y.min(other.loc.y);
        let bottom = (self.loc.y + self.size.h).max(other.loc.y + other.size.h);
        Self::new((left, top).into(), (right - left, bottom - top).into())
    }

    pub fn to_f64(self) -> Rectangle<f64> {
        Rectangle::new(
            self.loc.to_f64(),
            (f64::from(self.size.w), f64::from(self.size.h)).into(),
        )
    }
}
