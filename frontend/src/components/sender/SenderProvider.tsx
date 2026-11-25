import { createContext, useContext } from 'react'
import { useSender, type UseSenderReturn } from '@/hooks/useSender'

const SenderContext = createContext<UseSenderReturn | null>(null)

/** Keeps send state and Tauri progress/invite listeners alive across routes. */
export function SenderProvider({ children }: { children: React.ReactNode }) {
	const sender = useSender()
	return (
		<SenderContext.Provider value={sender}>{children}</SenderContext.Provider>
	)
}

export function useSenderContext(): UseSenderReturn {
	const context = useContext(SenderContext)
	if (!context) {
		throw new Error('useSenderContext must be used within SenderProvider')
	}
	return context
}
