//! The icons of `assets/icons`. Only their opacity counts: GPUI colours them.

/// The SVG named `$name`, without extension. A wrong name does not compile.
macro_rules! icon {
    ($name:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/icons/",
            $name,
            ".svg"
        ))
        .as_slice()
    };
}

pub(crate) use icon;
