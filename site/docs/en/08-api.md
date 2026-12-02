---
title: API
slug: api
---
# API

The REST API connects the panel to your website or shop. It uses **the same endpoints and checks as the web interface** – everything an admin can do in the panel, your website can do via API.

- **Keys:** create API keys under *Settings → API & website*. Optionally read-only and limited to specific IPs. Send them as `Authorization: Bearer nxf_…`.
- **Included:** customers, servers, nodes and gems, login links ("go to panel" buttons), webhooks, and controlling individual servers on behalf of customers (power, console, files, variables, SFTP).
- **Embedding:** console and file manager can be embedded into your own website with short-lived tokens.
- **WHMCS:** a ready-made module is included in the repository under `integrations/whmcs`.

The complete endpoint reference is currently available [in German](../de/api.html); an English version is planned.
