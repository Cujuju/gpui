use std::cell::Cell;

use gpui::{Modifiers, PinchEvent, Pixels, Point, TouchPhase};
use smallvec::SmallVec;
use windows::Win32::{
    Foundation::{LPARAM, POINT},
    UI::{
        Input::Touch::*,
        WindowsAndMessaging::{GetSystemMetrics, SM_XVIRTUALSCREEN},
    },
};

use crate::util::logical_point;

// The flags of `GESTUREINFO`, which the `windows` crate does not define.
pub(super) const GF_BEGIN: u32 = 0x1;
pub(super) const GF_END: u32 = 0x4;

/// Fingers closer together than this many pixels count as this far apart, so
/// that the scale stays finite.
const MIN_DISTANCE: i32 = 1;

/// Reads the gesture of a `WM_GESTURE` message. Its handle stays open.
pub(super) fn gesture_info(lparam: LPARAM) -> Option<GESTUREINFO> {
    let mut info = GESTUREINFO {
        cbSize: size_of::<GESTUREINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is valid and has its size set. Windows checks the handle.
    unsafe { GetGestureInfo(HGESTUREINFO(lparam.0 as _), &mut info) }.ok()?;
    Some(info)
}

/// The left edge of all screens together. It is negative with a screen to the
/// left of the main one.
pub(super) fn screens_left() -> i32 {
    // SAFETY: Takes no pointers.
    unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) }
}

/// The distance between the fingers in pixels. It is in the low half of the
/// arguments, and Windows moves it by the left edge of the screens as if it
/// were an x position.
fn finger_distance(info: &GESTUREINFO, screens_left: i32) -> u32 {
    let distance = (info.ullArguments as i32).saturating_sub(screens_left);
    distance.max(MIN_DISTANCE) as u32
}

#[derive(Clone, Copy)]
struct ActivePinch {
    /// Where the pinch started. All its events go there, as for the touches
    /// that GPUI recognizes itself.
    center: Point<Pixels>,
    distance: u32,
}

/// Translates the zoom gestures that Windows recognizes on a touchscreen.
#[derive(Default)]
pub(super) struct TouchPinch {
    active: Cell<Option<ActivePinch>>,
}

impl TouchPinch {
    /// Returns the events for a gesture message. `center` is the gesture's
    /// location in client pixels, `screens_left` comes from [`screens_left`].
    pub(super) fn events(
        &self,
        info: &GESTUREINFO,
        center: POINT,
        screens_left: i32,
        scale_factor: f32,
        modifiers: Modifiers,
    ) -> SmallVec<[PinchEvent; 2]> {
        let mut events = SmallVec::new();
        let mut push = |pinch: ActivePinch, phase, delta| {
            events.push(PinchEvent {
                position: pinch.center,
                delta,
                modifiers,
                phase,
            })
        };
        let id = GESTURECONFIG_ID(info.dwID);
        let begins = id == GID_ZOOM && info.dwFlags & GF_BEGIN != 0;
        // All fingers are up or a new zoom begins, but the last one never ended.
        if (begins || id == GID_END)
            && let Some(pinch) = self.active.take()
        {
            push(pinch, TouchPhase::Cancelled, 0.);
        }
        if id != GID_ZOOM {
            return events;
        }

        let distance = finger_distance(info, screens_left);
        let mut pinch = self.active.get().unwrap_or_else(|| {
            let center = logical_point(center.x as f32, center.y as f32, scale_factor);
            let pinch = ActivePinch { center, distance };
            push(pinch, TouchPhase::Started, 0.);
            pinch
        });
        if info.dwFlags & GF_END != 0 {
            push(pinch, TouchPhase::Ended, 0.);
            self.active.set(None);
            return events;
        }
        if distance != pinch.distance {
            let scale = f64::from(distance) / f64::from(pinch.distance);
            push(pinch, TouchPhase::Moved, (scale - 1.) as f32);
            pinch.distance = distance;
        }
        self.active.set(Some(pinch));
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px};

    const CENTER: POINT = POINT { x: 300, y: 150 };

    fn send(
        pinch: &TouchPinch,
        id: GESTURECONFIG_ID,
        flags: u32,
        distance: u64,
    ) -> Vec<(TouchPhase, f32)> {
        send_at(pinch, id, flags, distance, CENTER, 1.)
            .into_iter()
            .map(|event| (event.phase, event.delta))
            .collect()
    }

    fn send_at(
        pinch: &TouchPinch,
        id: GESTURECONFIG_ID,
        flags: u32,
        distance: u64,
        center: POINT,
        scale_factor: f32,
    ) -> Vec<PinchEvent> {
        let info = GESTUREINFO {
            dwID: id.0,
            dwFlags: flags,
            ullArguments: distance,
            ..Default::default()
        };
        pinch
            .events(&info, center, 0, scale_factor, Modifiers::default())
            .into_vec()
    }

    #[test]
    fn zoom_deltas_count_from_the_last_event() {
        let pinch = TouchPinch::default();
        let zoom = |flags, distance| send(&pinch, GID_ZOOM, flags, distance);
        assert_eq!(zoom(GF_BEGIN, 100), [(TouchPhase::Started, 0.)]);
        assert_eq!(zoom(0, 150), [(TouchPhase::Moved, 0.5)]);
        assert_eq!(zoom(0, 150), []);
        assert_eq!(zoom(0, 75), [(TouchPhase::Moved, -0.5)]);
        assert_eq!(zoom(GF_END, 75), [(TouchPhase::Ended, 0.)]);
        assert_eq!(send(&pinch, GID_END, 0, 0), []);
        assert_eq!(zoom(GF_BEGIN, 40), [(TouchPhase::Started, 0.)]);
    }

    #[test]
    fn a_zoom_without_an_end_is_cancelled() {
        let pinch = TouchPinch::default();
        let begin = || send(&pinch, GID_ZOOM, GF_BEGIN, 100);
        begin();
        assert_eq!(
            begin(),
            [(TouchPhase::Cancelled, 0.), (TouchPhase::Started, 0.)]
        );
        assert_eq!(send(&pinch, GID_END, 0, 0), [(TouchPhase::Cancelled, 0.)]);
        assert_eq!(send(&pinch, GID_END, 0, 0), []);
    }

    #[test]
    fn zoom_stays_finite_when_fingers_meet() {
        let pinch = TouchPinch::default();
        let zoom = |flags, distance| send(&pinch, GID_ZOOM, flags, distance);
        zoom(GF_BEGIN, 0);
        assert_eq!(zoom(0, 2), [(TouchPhase::Moved, 1.)]);
        assert_eq!(zoom(0, 0), [(TouchPhase::Moved, -0.5)]);
        assert_eq!(zoom(0, 0), []);
    }

    #[test]
    fn zoom_stays_at_its_first_center_in_logical_pixels() {
        let pinch = TouchPinch::default();
        let moved = POINT { x: 330, y: 180 };
        let started = send_at(&pinch, GID_ZOOM, GF_BEGIN, 150, CENTER, 1.5);
        let zoomed = send_at(&pinch, GID_ZOOM, 0, 300, moved, 1.5);
        let ended = send_at(&pinch, GID_ZOOM, GF_END, 300, moved, 1.5);
        assert_eq!(zoomed[0].delta, 1.);
        for event in [&started[0], &zoomed[0], &ended[0]] {
            assert_eq!(event.position, point(px(200.), px(100.)));
        }
    }

    #[test]
    fn zoom_is_the_same_with_a_screen_on_the_left() {
        // Recorded on Windows 10 with the fingers 192, 138 and 50 pixels apart.
        let recorded = [0xffff_f850, 0xffff_f81a, 0xffff_f7c2];
        let distances = recorded.map(|arguments| {
            let info = GESTUREINFO {
                ullArguments: arguments,
                ..Default::default()
            };
            finger_distance(&info, -2160)
        });
        assert_eq!(distances, [192, 138, 50]);
    }

    #[test]
    fn other_gestures_make_no_pinch() {
        let pinch = TouchPinch::default();
        for id in [
            GID_BEGIN,
            GID_PAN,
            GID_TWOFINGERTAP,
            GID_PRESSANDTAP,
            GID_END,
        ] {
            assert_eq!(send(&pinch, id, GF_BEGIN, 100), []);
        }
        send(&pinch, GID_ZOOM, GF_BEGIN, 100);
        assert_eq!(send(&pinch, GID_PAN, 0, 200), []);
        assert_eq!(send(&pinch, GID_ZOOM, 0, 200), [(TouchPhase::Moved, 1.)]);
    }
}
