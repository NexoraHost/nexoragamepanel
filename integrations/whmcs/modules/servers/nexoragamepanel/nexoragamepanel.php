<?php
/**
 * NexoraGamePanel – Server-Modul für WHMCS
 *
 * Legt bei einer Bestellung Kunde und Gameserver im Panel an, sperrt/entsperrt bei
 * Zahlungsproblemen, ändert Ressourcen bei Up-/Downgrades und löscht bei Kündigung
 * (der Server landet im Papierkorb des Panels und ist bis zum Ablauf der Frist
 * wiederherstellbar). Kunden kommen per „Zum Panel“ ohne Passwort ins Panel.
 *
 * Einrichtung: README.md im Download.
 *
 * Zuordnung WHMCS ↔ Panel (immer über feste Kennungen, nie über Namen):
 *   Kunde  → external_id "whmcs-client-<Kunden-ID>"
 *   Dienst → external_id "whmcs-service-<Dienst-ID>"
 */

if (!defined('WHMCS')) {
    die('This file cannot be accessed directly');
}

const NEXORAGAMEPANEL_MODULE_VERSION = '1.0.0';

// ---------------------------------------------------------------------------
// Metadaten und Produkt-Einstellungen
// ---------------------------------------------------------------------------

function nexoragamepanel_MetaData()
{
    return [
        'DisplayName' => 'NexoraGamePanel',
        'APIVersion' => '1.1',
        'RequiresServer' => true,
        'DefaultSSLPort' => '443',
        'ServiceSingleSignOnLabel' => 'Zum Panel',
        'AdminSingleSignOnLabel' => 'Im Panel öffnen',
    ];
}

/**
 * Produkt-Einstellungen (Module Settings). Reihenfolge = configoption1 … configoptionN.
 * Jede Einstellung lässt sich pro Bestellung über eine „konfigurierbare Option“ mit dem Namen in
 * Klammern überschreiben (z. B. eine Option „memory_mb|RAM“ für wählbaren Arbeitsspeicher).
 */
function nexoragamepanel_ConfigOptions()
{
    return [
        'template_id' => [
            'FriendlyName' => 'Gem (Spiel)',
            'Type' => 'text',
            'Size' => '40',
            'Loader' => 'nexoragamepanel_LoaderTemplates',
            'SimpleMode' => true,
            'Description' => 'Spiel-Vorlage im Panel (template_id)',
        ],
        'memory_mb' => [
            'FriendlyName' => 'RAM (MB)',
            'Type' => 'text',
            'Size' => '8',
            'Default' => '4096',
            'SimpleMode' => true,
        ],
        'cpu_percent' => [
            'FriendlyName' => 'CPU (%)',
            'Type' => 'text',
            'Size' => '8',
            'Default' => '200',
            'Description' => '100 = ein Kern',
            'SimpleMode' => true,
        ],
        'disk_mb' => [
            'FriendlyName' => 'Speicher (MB)',
            'Type' => 'text',
            'Size' => '8',
            'Default' => '20480',
            'Description' => '0 = unbegrenzt',
            'SimpleMode' => true,
        ],
        'backup_limit' => [
            'FriendlyName' => 'Backups',
            'Type' => 'text',
            'Size' => '4',
            'Default' => '3',
            'SimpleMode' => true,
        ],
        'database_limit' => [
            'FriendlyName' => 'Datenbanken',
            'Type' => 'text',
            'Size' => '4',
            'Default' => '1',
            'SimpleMode' => true,
        ],
        'additional_ports' => [
            'FriendlyName' => 'Zusätzliche Ports',
            'Type' => 'text',
            'Size' => '4',
            'Default' => '0',
            'Description' => 'Gebuchte Extra-Ports – die Ports, die das Spiel selbst braucht, kommen automatisch dazu',
        ],
        'cpu_class' => [
            'FriendlyName' => 'CPU-Klasse',
            'Type' => 'dropdown',
            'Options' => [
                '' => 'automatisch',
                'standard' => 'Standard',
                'performance' => 'Performance',
                'highend' => 'High-End',
            ],
            'SimpleMode' => true,
        ],
        'env' => [
            'FriendlyName' => 'Variablen',
            'Type' => 'textarea',
            'Rows' => '4',
            'Cols' => '40',
            'Description' => 'Eine pro Zeile: NAME=Wert (z. B. MINECRAFT_VERSION=latest). Kunden-Auswahl: konfigurierbare Option oder Eigenes Feld mit Namen „env:NAME“.',
        ],
        'purge' => [
            'FriendlyName' => 'Sofort endgültig löschen',
            'Type' => 'yesno',
            'Description' => 'Bei Kündigung nicht in den Papierkorb des Panels legen',
        ],
        // Neue Einstellungen immer hinten anfügen (WHMCS speichert sie nach Position).
        'split_limit' => [
            'FriendlyName' => 'Unterserver erlaubt',
            'Type' => 'text',
            'Size' => '4',
            'Default' => '0',
            'Description' => 'Kunde darf sein Paket selbst auf so viele weitere Server aufteilen (0 = aus)',
        ],
    ];
}

/** Auswahlliste der Gems für die Produkt-Einstellungen. */
function nexoragamepanel_LoaderTemplates(array $params)
{
    $list = nexoragamepanel_api($params, 'GET', '/api/admin/templates');
    $out = [];
    foreach ($list as $t) {
        $label = $t['name'];
        if (!empty($t['category'])) {
            $label = $t['category'] . ' – ' . $label;
        }
        $out[$t['id']] = $label;
    }
    asort($out, SORT_NATURAL | SORT_FLAG_CASE);
    return $out;
}

function nexoragamepanel_TestConnection(array $params)
{
    try {
        nexoragamepanel_api($params, 'GET', '/api/admin/templates');
        return ['success' => true, 'error' => ''];
    } catch (Exception $e) {
        return ['success' => false, 'error' => $e->getMessage()];
    }
}

// ---------------------------------------------------------------------------
// Lebenszyklus
// ---------------------------------------------------------------------------

function nexoragamepanel_CreateAccount(array $params)
{
    try {
        // Schon vorhanden (z. B. erneutes „Erstellen“ nach einem Fehler)? Dann fertig.
        if (nexoragamepanel_findServer($params) !== null) {
            return 'success';
        }
        $ownerId = nexoragamepanel_ensureUser($params);
        $body = [
            'name' => nexoragamepanel_serverName($params),
            'owner_id' => $ownerId,
            'external_id' => nexoragamepanel_serviceExternalId($params),
            'template_id' => nexoragamepanel_option($params, 'template_id'),
            'memory_mb' => (int) nexoragamepanel_option($params, 'memory_mb'),
            'cpu_percent' => (int) nexoragamepanel_option($params, 'cpu_percent'),
            'disk_mb' => (int) nexoragamepanel_option($params, 'disk_mb'),
            'backup_limit' => (int) nexoragamepanel_option($params, 'backup_limit'),
            'database_limit' => (int) nexoragamepanel_option($params, 'database_limit'),
            'additional_ports' => (int) nexoragamepanel_option($params, 'additional_ports'),
            'split_limit' => (int) nexoragamepanel_option($params, 'split_limit'),
            'env' => nexoragamepanel_env($params),
        ];
        if ($body['template_id'] === '') {
            return 'Kein Gem im Produkt eingestellt (Module Settings → Gem)';
        }
        $cpuClass = nexoragamepanel_option($params, 'cpu_class');
        if ($cpuClass !== '') {
            $body['cpu_class'] = $cpuClass;
        }
        try {
            $created = nexoragamepanel_api($params, 'POST', '/api/admin/servers', $body);
        } catch (NexoraGamePanelApiException $e) {
            // Gleicher Dienst liegt im Papierkorb (z. B. Kündigung rückgängig gemacht): zurückholen.
            if ($e->status === 409 && preg_match('/Papierkorb/u', $e->getMessage()) && preg_match('/([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})/', $e->getMessage(), $m)) {
                nexoragamepanel_api($params, 'POST', '/api/admin/trash/' . $m[1] . '/restore');
                nexoragamepanel_saveAddress($params, $m[1]);
                return 'success';
            }
            throw $e;
        }
        nexoragamepanel_saveAddress($params, (string) $created['id']);
        return 'success';
    } catch (Exception $e) {
        return $e->getMessage();
    }
}

function nexoragamepanel_SuspendAccount(array $params)
{
    return nexoragamepanel_setSuspended($params, true);
}

function nexoragamepanel_UnsuspendAccount(array $params)
{
    return nexoragamepanel_setSuspended($params, false);
}

function nexoragamepanel_setSuspended(array $params, $suspended)
{
    try {
        $server = nexoragamepanel_requireServer($params);
        nexoragamepanel_api($params, 'POST', '/api/admin/servers/' . $server['id'] . '/suspend', ['suspended' => $suspended]);
        return 'success';
    } catch (Exception $e) {
        return $e->getMessage();
    }
}

function nexoragamepanel_TerminateAccount(array $params)
{
    try {
        $server = nexoragamepanel_findServer($params);
        if ($server === null) {
            return 'success'; // im Panel schon weg
        }
        $purge = nexoragamepanel_option($params, 'purge') === 'on' ? '?purge=true' : '';
        nexoragamepanel_api($params, 'DELETE', '/api/admin/servers/' . $server['id'] . $purge);
        return 'success';
    } catch (Exception $e) {
        return $e->getMessage();
    }
}

/** Up-/Downgrade: neue Ressourcen wirken im Panel sofort, ohne Neustart. */
function nexoragamepanel_ChangePackage(array $params)
{
    try {
        $server = nexoragamepanel_requireServer($params);
        $body = [
            'memory_mb' => (int) nexoragamepanel_option($params, 'memory_mb'),
            'cpu_percent' => (int) nexoragamepanel_option($params, 'cpu_percent'),
            'disk_mb' => (int) nexoragamepanel_option($params, 'disk_mb'),
            'backup_limit' => (int) nexoragamepanel_option($params, 'backup_limit'),
            'database_limit' => (int) nexoragamepanel_option($params, 'database_limit'),
            'split_limit' => (int) nexoragamepanel_option($params, 'split_limit'),
            'additional_ports' => (int) nexoragamepanel_option($params, 'additional_ports'),
        ];
        // Andere CPU-Klasse gebucht: das Panel zieht den Server mit dem neuen Paket um.
        $cpuClass = nexoragamepanel_option($params, 'cpu_class');
        if ($cpuClass !== '') {
            $body['cpu_class'] = $cpuClass;
        }
        nexoragamepanel_api($params, 'PATCH', '/api/admin/servers/' . $server['id'], $body);
        return 'success';
    } catch (Exception $e) {
        return $e->getMessage();
    }
}

// ---------------------------------------------------------------------------
// Anmeldung ohne Passwort („Zum Panel“)
// ---------------------------------------------------------------------------

function nexoragamepanel_ServiceSingleSignOn(array $params)
{
    try {
        $server = nexoragamepanel_requireServer($params);
        $link = nexoragamepanel_api($params, 'POST', '/api/admin/users/' . $server['owner_id'] . '/login-link', [
            'redirect_to' => '/server/' . $server['id'],
        ]);
        return ['success' => true, 'redirectTo' => $link['url']];
    } catch (Exception $e) {
        return ['success' => false, 'errorMsg' => $e->getMessage()];
    }
}

/** Admins öffnen das Panel mit ihrem eigenen Admin-Konto (kein Login als Kunde). */
function nexoragamepanel_AdminSingleSignOn(array $params)
{
    try {
        $server = nexoragamepanel_findServer($params);
        $path = $server !== null ? '/server/' . $server['id'] : '/admin/servers';
        return ['success' => true, 'redirectTo' => nexoragamepanel_baseUrl($params) . $path];
    } catch (Exception $e) {
        return ['success' => false, 'errorMsg' => $e->getMessage()];
    }
}

// ---------------------------------------------------------------------------
// Anzeige im Kundenbereich und im Admin
// ---------------------------------------------------------------------------

function nexoragamepanel_ClientArea(array $params)
{
    try {
        $server = nexoragamepanel_findServer($params);
        if ($server === null) {
            return '<div class="alert alert-info">Der Server wird gerade eingerichtet.</div>';
        }
        $detail = nexoragamepanel_api($params, 'GET', '/api/servers/' . $server['id']);
        $state = nexoragamepanel_stateLabel($detail['state'] ?? '', !empty($server['suspended']));
        $address = htmlspecialchars(nexoragamepanel_publicAddress($detail, $server), ENT_QUOTES, 'UTF-8');
        $sso = 'clientarea.php?action=productdetails&id=' . (int) $params['serviceid'] . '&dosinglesignon=1';
        return '<div class="nexoragamepanel">'
            . '<p><strong>Adresse:</strong> <code>' . $address . '</code></p>'
            . '<p><strong>Status:</strong> ' . htmlspecialchars($state, ENT_QUOTES, 'UTF-8') . '</p>'
            . '<p><a class="btn btn-primary" href="' . htmlspecialchars($sso, ENT_QUOTES, 'UTF-8') . '" target="_blank" rel="noopener">Zum Panel</a></p>'
            . '</div>';
    } catch (Exception $e) {
        return '<div class="alert alert-warning">Serverdaten gerade nicht abrufbar.</div>';
    }
}

function nexoragamepanel_AdminServicesTabFields(array $params)
{
    try {
        $server = nexoragamepanel_findServer($params);
        if ($server === null) {
            return ['Panel' => 'Kein Server im Panel (Externe ID ' . htmlspecialchars(nexoragamepanel_serviceExternalId($params), ENT_QUOTES, 'UTF-8') . ')'];
        }
        $detail = nexoragamepanel_api($params, 'GET', '/api/servers/' . $server['id']);
        $url = nexoragamepanel_baseUrl($params) . '/server/' . $server['id'];
        return [
            'Panel-Server' => '<a href="' . htmlspecialchars($url, ENT_QUOTES, 'UTF-8') . '" target="_blank" rel="noopener">' . htmlspecialchars($server['name'], ENT_QUOTES, 'UTF-8') . '</a>',
            'Adresse' => htmlspecialchars(nexoragamepanel_publicAddress($detail, $server), ENT_QUOTES, 'UTF-8'),
            'Status' => htmlspecialchars(nexoragamepanel_stateLabel($detail['state'] ?? '', !empty($server['suspended'])), ENT_QUOTES, 'UTF-8'),
            'Ressourcen' => (int) $server['memory_mb'] . ' MB RAM · ' . (int) $server['cpu_percent'] . ' % CPU · ' . ((int) $server['disk_mb'] > 0 ? (int) $server['disk_mb'] . ' MB' : 'Platte frei'),
            'Node' => htmlspecialchars($server['node'] ?? '', ENT_QUOTES, 'UTF-8'),
        ];
    } catch (Exception $e) {
        return ['Panel' => 'Nicht erreichbar: ' . htmlspecialchars($e->getMessage(), ENT_QUOTES, 'UTF-8')];
    }
}

function nexoragamepanel_stateLabel($state, $suspended)
{
    if ($suspended) {
        return 'gesperrt';
    }
    $labels = [
        'running' => 'läuft',
        'starting' => 'startet',
        'stopping' => 'stoppt',
        'offline' => 'gestoppt',
        'installing' => 'wird installiert',
    ];
    return $labels[$state] ?? $state;
}

/** Öffentliche Adresse (Hauptport): lauscht der Server auf allen IPs, gilt die IP der Node. */
function nexoragamepanel_publicAddress(array $detail, array $server)
{
    foreach ((array) ($detail['addresses'] ?? []) as $a) {
        if (empty($a['primary'])) {
            continue;
        }
        $ip = (string) ($a['ip'] ?? '');
        if (($ip === '' || $ip === '0.0.0.0') && !empty($detail['node_public_ip'])) {
            $ip = (string) $detail['node_public_ip'];
        }
        return (strpos($ip, ':') !== false ? '[' . $ip . ']' : $ip) . ':' . (int) $a['port'];
    }
    return (string) ($server['address'] ?? '');
}

// ---------------------------------------------------------------------------
// Hilfsfunktionen
// ---------------------------------------------------------------------------

class NexoraGamePanelApiException extends Exception
{
    public $status;

    public function __construct($message, $status)
    {
        parent::__construct($message);
        $this->status = $status;
    }
}

function nexoragamepanel_baseUrl(array $params)
{
    $host = trim((string) ($params['serverhostname'] ?? ''));
    if ($host === '') {
        $host = trim((string) ($params['serverip'] ?? ''));
    }
    if ($host === '') {
        throw new Exception('Im WHMCS-Server fehlt der Hostname des Panels');
    }
    if (!preg_match('#^https?://#i', $host)) {
        $secure = !isset($params['serversecure']) || $params['serversecure'] === true || $params['serversecure'] === 'on' || $params['serversecure'] === '1';
        $host = ($secure ? 'https://' : 'http://') . $host;
        if (!empty($params['serverport'])) {
            $host .= ':' . (int) $params['serverport'];
        }
    }
    return rtrim($host, '/');
}

/** API-Schlüssel: Feld „Passwort“ oder „Access Hash“ des WHMCS-Servers. */
function nexoragamepanel_apiKey(array $params)
{
    foreach (['serveraccesshash', 'serverpassword'] as $k) {
        $v = trim((string) ($params[$k] ?? ''));
        if ($v !== '') {
            return $v;
        }
    }
    throw new Exception('Im WHMCS-Server fehlt der API-Schlüssel des Panels (Feld Passwort oder Access Hash)');
}

/**
 * Aufruf der Panel-API. Fehler kommen als NexoraGamePanelApiException mit der Meldung des Panels.
 * Der API-Schlüssel wird im WHMCS-Modulprotokoll ausgeblendet.
 */
function nexoragamepanel_api(array $params, $method, $path, $body = null)
{
    $key = nexoragamepanel_apiKey($params);
    $url = nexoragamepanel_baseUrl($params) . $path;
    $ch = curl_init($url);
    $headers = [
        'Authorization: Bearer ' . $key,
        'Accept: application/json',
        'User-Agent: NexoraGamePanel-WHMCS/' . NEXORAGAMEPANEL_MODULE_VERSION,
    ];
    $opts = [
        CURLOPT_CUSTOMREQUEST => $method,
        CURLOPT_RETURNTRANSFER => true,
        CURLOPT_CONNECTTIMEOUT => 10,
        CURLOPT_TIMEOUT => 60,
        CURLOPT_FOLLOWLOCATION => false,
    ];
    $payload = null;
    if ($body !== null) {
        $payload = json_encode($body, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
        $headers[] = 'Content-Type: application/json';
        $opts[CURLOPT_POSTFIELDS] = $payload;
    }
    $opts[CURLOPT_HTTPHEADER] = $headers;
    curl_setopt_array($ch, $opts);
    $raw = curl_exec($ch);
    $status = (int) curl_getinfo($ch, CURLINFO_HTTP_CODE);
    $curlError = curl_error($ch);
    curl_close($ch);

    if (function_exists('logModuleCall')) {
        logModuleCall('nexoragamepanel', $method . ' ' . $path, $payload, $raw, null, [$key]);
    }
    if ($raw === false) {
        throw new NexoraGamePanelApiException('Panel nicht erreichbar: ' . $curlError, 0);
    }
    $data = $raw === '' ? null : json_decode($raw, true);
    if ($status < 200 || $status >= 300) {
        $msg = is_array($data) && isset($data['error']) ? $data['error'] : ('HTTP ' . $status);
        $hints = [
            401 => ' – API-Schlüssel ungültig',
            403 => ' – Schlüssel hat keine Berechtigung (IP-Freigabe, nur-lesen?)',
        ];
        throw new NexoraGamePanelApiException($msg . ($hints[$status] ?? ''), $status);
    }
    return $data;
}

/**
 * Wert einer Produkt-Einstellung. Eine konfigurierbare Option mit gleichem Namen (vor dem „|“)
 * hat Vorrang – so lässt sich z. B. RAM im Bestellformular wählen.
 */
function nexoragamepanel_option(array $params, $name)
{
    if (!empty($params['configoptions']) && is_array($params['configoptions'])) {
        foreach ($params['configoptions'] as $optName => $value) {
            $base = trim(explode('|', (string) $optName)[0]);
            if (strcasecmp($base, $name) === 0 && $value !== '' && $value !== null) {
                return trim((string) $value);
            }
        }
    }
    $keys = array_keys(nexoragamepanel_ConfigOptions());
    $index = array_search($name, $keys, true);
    if ($index === false) {
        return '';
    }
    return trim((string) ($params['configoption' . ($index + 1)] ?? ''));
}

/** Variablen aus den Produkt-Einstellungen, konfigurierbaren Optionen und Eigenen Feldern („env:NAME“). */
function nexoragamepanel_env(array $params)
{
    $env = [];
    foreach (preg_split('/\r?\n/', nexoragamepanel_option($params, 'env')) as $line) {
        $line = trim($line);
        if ($line === '' || $line[0] === '#' || strpos($line, '=') === false) {
            continue;
        }
        list($k, $v) = explode('=', $line, 2);
        $env[trim($k)] = trim($v);
    }
    foreach (['configoptions', 'customfields'] as $source) {
        if (empty($params[$source]) || !is_array($params[$source])) {
            continue;
        }
        foreach ($params[$source] as $name => $value) {
            $base = trim(explode('|', (string) $name)[0]);
            if (stripos($base, 'env:') === 0 && (string) $value !== '') {
                $env[trim(substr($base, 4))] = trim((string) $value);
            }
        }
    }
    return (object) $env; // auch leer als JSON-Objekt {}
}

function nexoragamepanel_clientExternalId(array $params)
{
    return 'whmcs-client-' . (int) $params['userid'];
}

function nexoragamepanel_serviceExternalId(array $params)
{
    return 'whmcs-service-' . (int) $params['serviceid'];
}

function nexoragamepanel_serverName(array $params)
{
    $name = trim((string) ($params['domain'] ?? ''));
    if ($name === '' && isset($params['model']) && isset($params['model']->product)) {
        $name = (string) $params['model']->product->name;
    }
    if ($name === '') {
        $name = 'Gameserver ' . (int) $params['serviceid'];
    }
    return mb_substr($name, 0, 64);
}

/** Server zum Dienst suchen (über die externe ID); null, wenn es keinen gibt. */
function nexoragamepanel_findServer(array $params)
{
    $list = nexoragamepanel_api($params, 'GET', '/api/admin/servers?external_id=' . rawurlencode(nexoragamepanel_serviceExternalId($params)));
    return (is_array($list) && count($list) > 0) ? $list[0] : null;
}

function nexoragamepanel_requireServer(array $params)
{
    $server = nexoragamepanel_findServer($params);
    if ($server === null) {
        throw new Exception('Kein Server im Panel für diesen Dienst (Externe ID ' . nexoragamepanel_serviceExternalId($params) . ')');
    }
    return $server;
}

/**
 * Panel-Kunde zum WHMCS-Kunden: über die Kundennummer, sonst über die E-Mail (Kunde gab es schon
 * im Panel), sonst neu anlegen. Der Kunde meldet sich per „Zum Panel“ ohne Passwort an.
 */
function nexoragamepanel_ensureUser(array $params)
{
    $ext = nexoragamepanel_clientExternalId($params);
    $found = nexoragamepanel_api($params, 'GET', '/api/admin/users?external_id=' . rawurlencode($ext));
    if (is_array($found) && count($found) > 0) {
        return $found[0]['id'];
    }
    $email = strtolower(trim((string) ($params['clientsdetails']['email'] ?? '')));
    if ($email === '') {
        throw new Exception('Kunde hat keine E-Mail-Adresse');
    }
    $base = nexoragamepanel_username($params);
    for ($i = 0; $i < 5; $i++) {
        $username = $i === 0 ? $base : mb_substr($base, 0, 26) . '-' . ($i + 1);
        try {
            $created = nexoragamepanel_api($params, 'POST', '/api/admin/users', [
                'username' => $username,
                'email' => $email,
                'external_id' => $ext,
            ]);
            return $created['id'];
        } catch (NexoraGamePanelApiException $e) {
            if ($e->status !== 409) {
                throw $e;
            }
            // E-Mail schon im Panel (Kunde ohne WHMCS-Kennung): diesen Kunden verwenden.
            $all = nexoragamepanel_api($params, 'GET', '/api/admin/users');
            foreach ((array) $all as $u) {
                if (strtolower((string) ($u['email'] ?? '')) === $email) {
                    if (!empty($u['is_admin'])) {
                        throw new Exception('Die E-Mail gehört einem Administrator im Panel – bitte eine andere verwenden');
                    }
                    return $u['id'];
                }
            }
            // Sonst war der Benutzername vergeben: nächster Versuch mit Zusatz.
        }
    }
    throw new Exception('Kein freier Benutzername im Panel gefunden');
}

/** Benutzername aus dem Kundennamen: 3–32 Zeichen, nur a-z 0-9 . _ - */
function nexoragamepanel_username(array $params)
{
    $first = (string) ($params['clientsdetails']['firstname'] ?? '');
    $map = ['ä' => 'ae', 'ö' => 'oe', 'ü' => 'ue', 'ß' => 'ss', 'Ä' => 'ae', 'Ö' => 'oe', 'Ü' => 'ue'];
    $name = strtolower(strtr($first, $map));
    $name = preg_replace('/[^a-z0-9]+/', '', $name);
    $name = substr($name, 0, 20);
    if (strlen($name) < 2) {
        $name = 'kunde';
    }
    return $name . '-' . (int) $params['userid'];
}

/** Öffentliche Adresse im Dienst speichern (sichtbar in WHMCS als „Dedizierte IP“). */
function nexoragamepanel_saveAddress(array $params, $serverId)
{
    if (!class_exists('\WHMCS\Database\Capsule')) {
        return;
    }
    try {
        $detail = nexoragamepanel_api($params, 'GET', '/api/servers/' . $serverId);
        $address = nexoragamepanel_publicAddress($detail, []);
        if ($address === '') {
            return;
        }
        \WHMCS\Database\Capsule::table('tblhosting')
            ->where('id', (int) $params['serviceid'])
            ->update(['dedicatedip' => (string) $address]);
    } catch (Exception $e) {
        // Anzeige-Komfort – Fehler hier dürfen die Bestellung nicht scheitern lassen.
    }
}
