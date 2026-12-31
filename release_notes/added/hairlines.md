gpui: Add `Window::paint_hairlines` for straight lines at most one device pixel
wide. Each column or row a line crosses gets one pixel of ink, split between
the two nearest pixels, so thin diagonal lines have an even weight.
