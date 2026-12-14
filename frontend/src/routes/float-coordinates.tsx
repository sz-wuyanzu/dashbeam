/** Wry 0.57's drag payload is tagged PhysicalPosition on every platform, but
 * Cocoa draggingLocation and GTK drag-motion report local logical points.
 * Only WebView2's ScreenToClient result needs conversion to DOM pixels. */
export function floatingDropPoint(
	position: { x: number; y: number },
	windows: boolean,
	devicePixelRatio: number
) {
	const scale = windows ? devicePixelRatio : 1
	return { x: position.x / scale, y: position.y / scale }
}
