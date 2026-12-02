// Einstieg: erst die Sprache laden (Englisch nur, wenn gebraucht – spart deutschen Nutzern rund
// 230 KB), dann die Oberfläche. So stimmen auch Texte, die beim Laden eines Moduls entstehen.
import { loadLang } from './i18n'

loadLang().then(() => import('./app'))
