import { en_admin1 } from './en.admin1'
import { en_admin2 } from './en.admin2'
import { en_backend } from './en.backend'
import { en_common } from './en.common'
import { en_extra } from './en.extra'
import { en_gems } from './en.gems'
import { en_server } from './en.server'

/** Alle englischen Texte (pro Bereich gepflegt). */
export const en: Record<string, string> = { ...en_backend, ...en_common, ...en_server, ...en_admin1, ...en_admin2, ...en_extra, ...en_gems }
