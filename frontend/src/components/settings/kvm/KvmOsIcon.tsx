import type { KvmOs } from '@/lib/kvm-types'
import { cn } from '@/lib/utils'

interface KvmOsIconProps {
	os: KvmOs
	className?: string
}

export function KvmOsIcon({ os, className }: KvmOsIconProps) {
	if (os === 'macos') {
		return (
			<svg
				aria-hidden="true"
				className={cn('size-3.5 shrink-0', className)}
				fill="currentColor"
				viewBox="0 0 24 24"
				xmlns="http://www.w3.org/2000/svg"
			>
				<title>macOS</title>
				<path d="M18.71 19.5c-.83 1.24-1.71 2.45-3.05 2.47-1.34.03-1.77-.79-3.29-.79-1.53 0-2 .77-3.27.82-1.31.05-2.3-1.32-3.14-2.53C4.25 17 2.94 12.45 4.7 9.39c.87-1.52 2.43-2.48 4.12-2.51 1.28-.02 2.5.87 3.29.87.78 0 2.26-1.07 3.81-.91.65.03 2.47.26 3.64 1.98-.09.06-2.17 1.28-2.15 3.81.03 3.02 2.65 4.03 2.68 4.04-.03.07-.42 1.44-1.38 2.83M15.96 6.33c.68-.82 1.14-1.97 1.01-3.11-.98.04-2.16.65-2.86 1.47-.62.72-1.17 1.89-1.02 3.01 1.09.08 2.19-.55 2.87-1.37" />
			</svg>
		)
	}

	if (os === 'android') {
		return (
			<svg
				aria-hidden="true"
				className={cn('size-3.5 shrink-0', className)}
				fill="currentColor"
				viewBox="0 0 24 24"
				xmlns="http://www.w3.org/2000/svg"
			>
				<title>Android</title>
				<path d="M17.6 9.48l1.84-3.18c.16-.31.04-.69-.26-.85-.29-.15-.65-.06-.83.22l-1.88 3.24a11.463 11.463 0 0 0-8.94 0L5.65 5.67c-.19-.29-.54-.38-.83-.22-.3.16-.42.54-.26.85l1.84 3.18C4.82 10.65 3.63 12.66 3.5 15h17c-.13-2.34-1.32-4.35-2.9-5.52zM9 12.75a.75.75 0 1 1 0-1.5.75.75 0 0 1 0 1.5zm6 0a.75.75 0 1 1 0-1.5.75.75 0 0 1 0 1.5z" />
			</svg>
		)
	}

	return (
		<svg
			aria-hidden="true"
			className={cn('size-3.5 shrink-0', className)}
			fill="currentColor"
			viewBox="0 0 24 24"
			xmlns="http://www.w3.org/2000/svg"
		>
			<title>Windows</title>
			<path d="M3 5.55 10.35 4.5v7.05H3V5.55Zm8.45-1.2L21 3v8.55h-9.55V4.35ZM3 12.55h7.35v7.05L3 18.55v-6Zm8.45 0H21V21l-9.55-1.35v-7.1Z" />
		</svg>
	)
}
