// NexoraGamePanel-Bausteine zum Einbetten in fremde Webseiten.
//   <script src="https://panel.example.de/embed/nexoforge-embed.js" defer></script>
//   <nexoforge-console server="<id>" token-url="/mein-backend/nexoforge-token"></nexoforge-console>
//   <nexoforge-files server="<id>" token-url="/mein-backend/nexoforge-token"></nexoforge-files>

// Muss zuerst kommen: Texte sind da, bevor die Bausteine ihre Beschriftungen bilden.
import './lang'
import { NexoraGamePanelConsole } from './console'
import { NexoraGamePanelFiles } from './files'

if (!customElements.get('nexoforge-console')) customElements.define('nexoforge-console', NexoraGamePanelConsole)
if (!customElements.get('nexoforge-files')) customElements.define('nexoforge-files', NexoraGamePanelFiles)
