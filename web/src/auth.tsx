import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from 'react'
import { api, type User } from './api'

type AuthCtx = {
  user: User | null
  loading: boolean
  /** Liefert ein Ticket, wenn noch der Code der Zwei-Faktor-Anmeldung nötig ist. */
  login: (login: string, password: string) => Promise<string | null>
  verify2fa: (ticket: string, code: string) => Promise<void>
  logout: () => Promise<void>
  /** Sitzung neu laden (z. B. nach Registrierung über eine Einladung). */
  refresh: () => Promise<void>
}

const Ctx = createContext<AuthCtx | null>(null)

export function AuthProvider({ children }: { children: ReactNode }) {
  const [user, setUser] = useState<User | null>(null)
  const [loading, setLoading] = useState(true)

  useEffect(() => {
    api
      .get<User>('/api/auth/me')
      .then(setUser)
      .catch(() => setUser(null))
      .finally(() => setLoading(false))
    const onUnauthorized = () => setUser(null)
    window.addEventListener('nexo:unauthorized', onUnauthorized)
    return () => window.removeEventListener('nexo:unauthorized', onUnauthorized)
  }, [])

  const login = useCallback(async (login: string, password: string) => {
    const r = await api.post<User | { two_factor: true; ticket: string }>('/api/auth/login', { login, password })
    if ('two_factor' in r) return r.ticket
    setUser(r)
    return null
  }, [])

  const verify2fa = useCallback(async (ticket: string, code: string) => {
    setUser(await api.post<User>('/api/auth/2fa', { ticket, code }))
  }, [])

  const logout = useCallback(async () => {
    await api.post('/api/auth/logout').catch(() => {})
    setUser(null)
  }, [])

  const refresh = useCallback(async () => {
    setUser(await api.get<User>('/api/auth/me').catch(() => null))
  }, [])

  return <Ctx.Provider value={{ user, loading, login, verify2fa, logout, refresh }}>{children}</Ctx.Provider>
}

export function useAuth() {
  const c = useContext(Ctx)
  if (!c) throw new Error('useAuth außerhalb von AuthProvider')
  return c
}
