import {
	ArrowLeft,
	ArrowRight,
	BellRing,
	CheckCircle2,
	ChevronDown,
	ChevronLeft,
	ChevronRight,
	ChevronUp,
	FilterX,
	Hexagon,
	Home,
	Info,
	Languages,
	type LucideIcon,
	type LucideProps,
	MonitorSmartphone,
	Network,
	Palette,
	PanelLeft,
	Search,
	Settings,
	User,
	Users,
	X,
	XCircle,
} from 'lucide-react'

const ICONS = {
	ArrowLeft,
	ArrowRight,
	Palette,
	BellRinging: BellRing,
	Network,
	House: Home,
	CheckCircle: CheckCircle2,
	XCircle,
	User,
	Users,
	MagnifyingGlass: Search,
	GearSix: Settings,
	Devices: MonitorSmartphone,
	CaretDown: ChevronDown,
	CaretUp: ChevronUp,
	CaretLeft: ChevronLeft,
	Hexagon,
	FunnelSimpleX: FilterX,
	Info,
	CaretRight: ChevronRight,
	Translate: Languages,
	Sidebar: PanelLeft,
	X,
} as const satisfies Record<string, LucideIcon>

export type IconName = keyof typeof ICONS

export type LazyIconProps = LucideProps & {
	name: IconName
	/** @deprecated Ignored by Lucide icons; kept for call-site compatibility. */
	weight?: 'thin' | 'light' | 'regular' | 'bold' | 'fill' | 'duotone'
}

export function LazyIcon({
	name,
	weight: _weight,
	size = 14,
	...props
}: LazyIconProps) {
	const Icon = ICONS[name]

	if (Icon) return <Icon size={size} {...props} />
	return null
}
