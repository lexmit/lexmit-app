use super::*;
use std::time::Instant;

const SLIDE: f32 = 0.18;
const GRAB: f32 = 12.;

pub(super) fn clamp_width(desired: f32, window: f32) -> f32 {
    // Reserve two 300px columns, the gap and the four page insets.
    let max = window - (600. + GAP + 4. * GUTTER);
    desired.clamp(220., max.min(480.))
}

struct Slide {
    start: Instant,
    from: f32,
    to: f32,
}

impl Slide {
    fn sample(&self, now: Instant) -> f32 {
        let t = now.duration_since(self.start).as_secs_f32() / SLIDE;
        if t >= 1. {
            return self.to;
        }
        self.from + (self.to - self.from) * t * t * (3. - 2. * t)
    }
}

#[derive(Default)]
pub(crate) struct Sidebar {
    pub(super) hidden: bool,
    slide: Option<Slide>,
    origin: Option<(Pixels, f32)>,
    preview: Option<u16>,
}

impl Sidebar {
    fn reveal(&self, now: Instant) -> f32 {
        self.slide
            .as_ref()
            .map_or(if self.hidden { 0. } else { 1. }, |slide| slide.sample(now))
    }

    fn drag_width(&self, pointer: Pixels, window: f32) -> Option<u16> {
        let (x, initial) = self.origin?;
        let delta = f32::from(pointer - x);
        // Ignore clicks, but use the release position even for a one-event drag.
        if self.preview.is_none() && delta.abs() < 3. {
            return None;
        }
        Some(clamp_width(initial + delta, window).round() as u16)
    }

    pub(super) fn moving(&self) -> bool {
        self.slide.is_some()
    }

    pub(super) fn toggle(&mut self) {
        let start = Instant::now();
        let from = self.reveal(start);
        self.hidden = !self.hidden;
        self.slide = Some(Slide {
            start,
            from,
            to: if self.hidden { 0. } else { 1. },
        });
    }

    pub(super) fn layout(
        &mut self,
        width: f32,
        height: f32,
        saved: Option<u16>,
        window: &mut Window,
        cx: &App,
    ) -> Layout {
        let now = Instant::now();
        if width < SIDEBAR_RETURNS {
            self.origin = None;
            self.preview = None;
        }
        if let Some(slide) = &self.slide {
            if width < SIDEBAR_RETURNS
                || cx.reduce_motion()
                || now.duration_since(slide.start).as_secs_f32() >= SLIDE
            {
                self.slide = None;
            } else {
                window.request_animation_frame();
            }
        }
        Layout::with_sidebar(width, height, self.preview.or(saved), self.reveal(now))
    }
}

struct ResizeSidebar;

impl Editor {
    pub(super) fn sidebar_panel(
        &self,
        corner: Pixels,
        width: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        // Slide a full-width page under a clip so labels never reflow during a toggle.
        div()
            .relative()
            .overflow_hidden()
            .flex_shrink_0()
            .h_full()
            .w(px(self.layout.width - self.layout.workspace))
            .child(
                div()
                    .absolute()
                    .right_0()
                    .top_0()
                    .h_full()
                    .w(px(width))
                    .child(self.languages(corner, width, cx)),
            )
    }

    fn finish_sidebar_drag(
        &mut self,
        event: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width = self.sidebar.drag_width(event.position.x, self.layout.width);
        self.sidebar.origin = None;
        self.sidebar.preview = None;
        if let Some(width) = width {
            self.projects.set_sidebar_width(Some(width));
            cx.notify();
        }
    }

    pub(super) fn sidebar_handle(&self, cx: &Context<Self>) -> impl IntoElement {
        let edge = self.layout.width - self.layout.workspace;
        div()
            .id("resize-languages")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(edge - GRAB / 2.))
            .w(px(GRAB))
            .occlude()
            .cursor_col_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        view.sidebar.origin = None;
                        view.projects.set_sidebar_width(None);
                        cx.notify();
                    } else {
                        view.sidebar.origin = Some((event.position.x, edge));
                    }
                    cx.stop_propagation();
                }),
            )
            .on_drag(ResizeSidebar, |_, _, _, cx| cx.new(|_| EmptyView))
            .on_drag_move(
                cx.listener(|view, event: &DragMoveEvent<ResizeSidebar>, _, cx| {
                    if let Some(width) = view
                        .sidebar
                        .drag_width(event.event.position.x, view.layout.width)
                    {
                        view.sidebar.preview = Some(width);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_sidebar_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_sidebar_drag))
    }
}

#[cfg(test)]
mod tests {
    use super::{Instant, Layout, SLIDE, Sidebar, Slide, px};
    use std::time::Duration;

    #[test]
    fn releasing_a_fast_drag_uses_the_pointer_offset_but_a_click_keeps_auto_width() {
        let sidebar = Sidebar {
            origin: Some((px(276.), 272.)),
            ..Default::default()
        };
        assert_eq!(sidebar.drag_width(px(277.), 1100.), None);
        assert_eq!(sidebar.drag_width(px(309.), 1100.), Some(305));
    }

    #[test]
    fn custom_width_yields_to_the_columns_and_returns_when_there_is_room() {
        let layout = |width| Layout::with_sidebar(width, 700., Some(450), 1.);
        assert_eq!(layout(1450.).sidebar, Some(450.));
        assert_eq!(layout(1000.).column(false), 300.);
        assert_eq!(layout(990.).sidebar, None);
        assert_eq!(layout(1450.).sidebar, Some(450.));
        assert_eq!(
            Layout::with_sidebar(1000., 700., Some(1), 1.).sidebar,
            Some(220.)
        );
        assert_eq!(
            Layout::with_sidebar(1800., 700., Some(999), 1.).sidebar,
            Some(480.)
        );
    }

    #[test]
    fn halfway_through_a_slide_only_half_the_panel_takes_space() {
        let start = Instant::now();
        let close = Slide {
            start,
            from: 1.,
            to: 0.,
        };
        let halfway = start + Duration::from_secs_f32(SLIDE / 2.);
        let fraction = close.sample(halfway);
        let layout = Layout::with_sidebar(1200., 700., Some(320), fraction);
        assert_eq!(layout.sidebar, Some(320.));
        assert_eq!(layout.workspace, 1040.);
        assert_eq!(layout.record_reveal, 0.5);
        assert_eq!(Layout::new(1200., 700.).record_reveal, 0.);
        assert_eq!(Layout::new(780., 480.).record_reveal, 1.);
        assert_eq!(
            Layout::with_sidebar(1200., 700., Some(320), 0.).record_reveal,
            1.
        );
        let reopen = Slide {
            start: halfway,
            from: fraction,
            to: 1.,
        };
        assert_eq!(reopen.sample(halfway), fraction);
        assert_eq!(reopen.sample(halfway + Duration::from_secs(1)), 1.);
    }
}
