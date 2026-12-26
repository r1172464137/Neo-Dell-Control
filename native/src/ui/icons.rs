use nsh_core::{element::ImageSrc, prelude::*};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Logo,
    Menu,
    Home,
    Fan,
    Wind,
    Battery,
    Charging,
    Layers,
    Laptop,
    Settings,
    Down,
    Left,
    Right,
    Close,
    Refresh,
    Copy,
    Plus,
    Trash,
    Sun,
    Moon,
    Info,
}

impl Icon {
    pub(crate) fn drawing(self) -> &'static str {
        match self {
            Self::Logo => {
                r#"<g fill="currentColor" stroke="none"><path d="M11.8 11.5Q12.3 7 8.6 2.8C16 -1 19.2 7.3 13.1 11.5Z"/><path d="M12.5 11.8Q17 12.3 21.2 8.6C25 16 16.7 19.2 12.5 13.1Z"/><path d="M12.2 12.5Q11.7 17 15.4 21.2C8 25 4.8 16.7 10.9 12.5Z"/><path d="M11.5 12.2Q7 11.7 2.8 15.4C-1 8 7.3 4.8 11.5 10.9Z"/></g>"#
            }
            Self::Menu => r#"<path d="M3 6h18M3 12h18M3 18h18"/>"#,
            Self::Home => {
                r#"<path d="M3 10.6 11 3.4q1-.9 2 0l8 7.2V20a1 1 0 0 1-1 1h-5v-7H9v7H4a1 1 0 0 1-1-1Z"/>"#
            }
            Self::Fan => {
                r#"<g stroke-width="1.3"><circle cx="12" cy="12" r="1.35"/><path d="M11.6 10.7C11.7 7.6 10 5.4 7.8 3.6c5.4-4.3 12.1 1.1 5.2 7.6M13.3 11.6c3.1.1 5.3-1.6 7.1-3.8 4.3 5.4-1.1 12.1-7.6 5.2M12.4 13.3c-.1 3.1 1.6 5.3 3.8 7.1-5.4 4.3-12.1-1.1-5.2-7.6M10.7 12.4C7.6 12.3 5.4 14 3.6 16.2c-4.3-5.4 1.1-12.1 7.6-5.2"/></g>"#
            }
            Self::Wind => {
                r#"<path d="M2 8h10a2.6 2.6 0 1 0-2.6-2.6M2 12h17a2.6 2.6 0 1 0-2.6-2.6M2 16h11a2.6 2.6 0 1 1-2.6 2.6"/>"#
            }
            Self::Battery => {
                r#"<rect x="1.5" y="6.5" width="18.5" height="11" rx="1.6"/><path d="M22.2 10.5v3"/>"#
            }
            Self::Charging => {
                r#"<rect x="1" y="6" width="19" height="12" rx="1.6"/><path d="M22.5 10.5v3"/><path fill="currentColor" stroke="none" d="m11.8 6.8-5 6.1h3.3l-.9 4.5 5.1-6.4h-3.5z"/>"#
            }
            Self::Layers => r#"<path d="m2 7 10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5"/>"#,
            Self::Laptop => {
                r#"<rect x="3" y="4.5" width="18" height="13" rx="1.5"/><path d="m3 17.5-2 2q-.4.7.5.7h21q.9 0 .5-.7l-2-2"/>"#
            }
            Self::Settings => {
                r#"<circle cx="12" cy="12" r="3.3"/><path d="M9.4 4 10 1.8h4l.6 2.2 1.9.9 2.2-1.1 2.6 3-1.2 2 .7 2 2.1.8-.4 3.9-2.3.4-1.2 1.8.7 2.2-3.3 2-1.8-1.5-2.1.2-1.2 1.9-3.8-1 .1-2.4-1.5-1.4-2.3.3-1.5-3.6 1.8-1.5-.1-2.1-1.7-1.7L4 5.6l2.3.5L8 4.7Z" transform="translate(-.45 -.25) scale(.995)"/>"#
            }
            Self::Down => r#"<path d="m5 9 7 7 7-7"/>"#,
            Self::Left => r#"<path d="m15 5-7 7 7 7"/>"#,
            Self::Right => r#"<path d="m9 5 7 7-7 7"/>"#,
            Self::Close => r#"<path d="M5 5l14 14M5 19 19 5"/>"#,
            Self::Refresh => {
                r#"<path d="M21 4v6h-6M3 20v-6h6M4 9a8.5 8.5 0 0 1 16.4.2M20 15a8.5 8.5 0 0 1-16.4-.2"/>"#
            }
            Self::Copy => {
                r#"<rect x="8" y="8" width="12" height="13" rx="2"/><path d="M16 8V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h3"/>"#
            }
            Self::Plus => r#"<path d="M4 12h16M12 4v16"/>"#,
            Self::Trash => r#"<path d="M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7M14 10v7"/>"#,
            Self::Sun => {
                r#"<circle cx="12" cy="12" r="4"/><path d="M12 1v3M12 20v3M1 12h3M20 12h3M4 4l2 2m12 12 2 2M4 20l2-2M18 6l2-2"/>"#
            }
            Self::Moon => r#"<path d="M21 15A9.5 9.5 0 1 1 9 3a9 9 0 0 0 12 12Z"/>"#,
            Self::Info => r#"<circle cx="12" cy="12" r="9.5"/><path d="M12 11v6M12 7v.5"/>"#,
        }
    }
}

pub fn icon(name: Icon, side: f32) -> Svg {
    let body = name.drawing();
    let source = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.55" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    );
    svg(ImageSrc::svg_markup(&source))
        .size(px(side))
        .flex_shrink_0()
}
