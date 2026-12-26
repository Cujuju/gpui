gpui: Paint gradients with up to eight stops using `linear_gradient_with_stops`,
and circles or ellipses using `radial_gradient`. `linear_gradient` works as before.
Gradient stops now keep 8 bits per color channel, and the serialized form of
`Background` has changed.
