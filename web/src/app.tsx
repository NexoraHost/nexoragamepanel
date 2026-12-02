import { StrictMode, lazy, Suspense, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { BrowserRouter, Navigate, Route, Routes } from 'react-router'
import './index.css'
// Sprache ist schon geladen (siehe main.tsx).
import { AuthProvider, useAuth } from './auth'
import { BrandingProvider } from './branding'
import { Layout } from './components/Layout'
import { Spinner } from './components/ui'
import Login from './pages/Login'
import Invite from './pages/Invite'
import ResetPassword from './pages/ResetPassword'
import Servers from './pages/Servers'
import CmsPage, { PublicCmsPage } from './pages/CmsPage'
import { api } from './api'

const Setup = lazy(() => import('./pages/Setup'))
type SetupState = { required: boolean; domain: string | null; server_ips: string[] }

const ServerPage = lazy(() => import('./pages/server/ServerPage'))
const AdminOverview = lazy(() => import('./pages/admin/Overview'))
const AdminServers = lazy(() => import('./pages/admin/Servers'))
const AdminNodes = lazy(() => import('./pages/admin/Nodes'))
const AdminTemplates = lazy(() => import('./pages/admin/Templates'))
const AdminGemEditor = lazy(() => import('./pages/admin/GemEditor'))
const AdminUsers = lazy(() => import('./pages/admin/Users'))
const AdminAnnouncements = lazy(() => import('./pages/admin/Announcements'))
const AdminDatabases = lazy(() => import('./pages/admin/Databases'))
const AdminMigrate = lazy(() => import('./pages/admin/Migrate'))
const AdminTrash = lazy(() => import('./pages/admin/Trash'))
const AdminPages = lazy(() => import('./pages/admin/Pages'))
const AdminSettings = lazy(() => import('./pages/admin/Settings'))
const Account = lazy(() => import('./pages/Account'))
const Help = lazy(() => import('./pages/Help'))

function App() {
  const { user, loading } = useAuth()
  const [setup, setSetup] = useState<SetupState | null>(null)
  useEffect(() => {
    api.get<SetupState>('/api/setup').then(setSetup).catch(() => setSetup({ required: false, domain: null, server_ips: [] }))
  }, [])
  if (loading || !setup) return <Spinner />
  if (setup.required)
    return (
      <Suspense fallback={<Spinner />}>
        <Setup initialDomain={setup.domain} serverIps={setup.server_ips} />
      </Suspense>
    )
  // Einladungslink: angemeldet und abgemeldet erreichbar.
  const invite = window.location.pathname.match(/^\/einladung\/([^/]+)$/)
  if (invite) return <Invite token={decodeURIComponent(invite[1])} />
  const reset = window.location.pathname.match(/^\/passwort\/([^/]+)$/)
  if (reset) return <ResetPassword token={decodeURIComponent(reset[1])} />
  // Öffentliche CMS-Seiten des Hosters (Regeln, FAQ …) auch ohne Anmeldung.
  const cms = window.location.pathname.match(/^\/seite\/([a-z0-9-]+)$/)
  if (cms && !user) return <PublicCmsPage slug={cms[1]} />
  if (!user) return <Login />
  return (
    <Suspense fallback={<Spinner />}>
      <Routes>
        <Route element={<Layout />}>
          <Route index element={<Servers />} />
          <Route path="server/:id/*" element={<ServerPage />} />
          <Route path="account" element={<Account />} />
          <Route path="hilfe/:doc" element={<Help />} />
          <Route path="seite/:slug" element={<CmsPage />} />
          {user.is_admin && (
            <>
              <Route path="admin" element={<AdminOverview />} />
              <Route path="admin/servers" element={<AdminServers />} />
              <Route path="admin/nodes" element={<AdminNodes />} />
              <Route path="admin/templates" element={<AdminTemplates />} />
              {/* Neue Gems entstehen per Datei (Import), nicht im Formular. */}
              <Route path="admin/templates/new" element={<Navigate to="/admin/templates" replace />} />
              <Route path="admin/templates/:id" element={<AdminGemEditor />} />
              <Route path="admin/users" element={<AdminUsers />} />
              {/* Frühere Adressen der Einstellungsseiten (Lesezeichen, Links in Mails/Doku). */}
              <Route path="admin/design/*" element={<Navigate to="/admin/settings/design" replace />} />
              <Route path="admin/api" element={<Navigate to="/admin/settings/api" replace />} />
              <Route path="admin/updates" element={<Navigate to="/admin/settings/updates" replace />} />
              <Route path="admin/settings" element={<Navigate to="/admin/settings/design" replace />} />
              <Route path="admin/settings/:section" element={<AdminSettings />} />
              <Route path="admin/announcements" element={<AdminAnnouncements />} />
              <Route path="admin/databases" element={<AdminDatabases />} />
              <Route path="admin/security" element={<Navigate to="/admin/settings/security" replace />} />
              <Route path="admin/backups" element={<Navigate to="/admin/settings/backups" replace />} />
              <Route path="admin/migrate" element={<AdminMigrate />} />
              <Route path="admin/trash" element={<AdminTrash />} />
              <Route path="admin/pages" element={<AdminPages />} />
              <Route path="admin/pages/:id" element={<AdminPages />} />
            </>
          )}
          <Route path="*" element={<Navigate to="/" replace />} />
        </Route>
      </Routes>
    </Suspense>
  )
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <BrowserRouter>
      <BrandingProvider>
        <AuthProvider>
          <App />
        </AuthProvider>
      </BrandingProvider>
    </BrowserRouter>
  </StrictMode>,
)
