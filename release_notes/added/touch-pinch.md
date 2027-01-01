gpui: Recognize a pinch from two touches and send it as `PinchEvent`s. The
second touch must land before the first becomes a scroll, a long press or a
drag. Touchscreens on iOS and the web gain this. A claimed `TouchDragEvent`
gets `TouchPhase::Cancelled` when the pinch starts.
