---
title: Migrating from Pterodactyl
slug: pterodactyl
---
# Migrating from Pterodactyl and Pelican

NexoraGamePanel imports **users, eggs (as gems), servers and their files** directly from a running Pterodactyl or Pelican panel. Your old panel stays unchanged. You can test the migration and run it again as often as you like – users and servers already imported are skipped.

This guide takes you step by step from the old panel to the new one. For most hosts it takes about an hour, plus the time needed to copy the game data.

## What is imported

| Imported | Not imported |
|---|---|
| Users with name and email | Passwords – customers set a new one via an email link |
| Eggs used by servers (as gems) | Subusers |
| Servers with RAM, CPU, disk, number of backups and databases | Schedules |
| Server startup variables | Databases and their contents |
| Number of ports per server | Old IP addresses and ports |
| Suspended servers stay suspended | Existing backups |
| All files and worlds (optional) | API keys |

## Overview

| Step | Time |
|---|---|
| 1. Preparation: panel, node, email, firewall | about 20 minutes |
| 2. Create keys in Pterodactyl | 5 minutes |
| 3. Test run with one server | about 15 minutes |
| 4. Import all servers | depends on data size |
| 5. Inform your customers | 5 minutes |
| 6. Switch over and shut down the old panel | once everything runs |

## Step 1: Preparation

1. **[Install](installation.html) NexoraGamePanel** – ideally on its own server or VM. Pterodactyl can keep running alongside.
2. **Connect at least one [node](nodes.html).** You can use new machines or an existing Pterodactyl machine. Docker and Wings may keep running there as long as no port is used twice. The cleanest setup is a separate machine per panel.
3. **Plan enough space:** the node needs as much RAM and disk as the servers you import, plus room for the archive while copying.
4. **Open the ports:** the node assigns ports from its range (default 25565–26565). Open this range once in the node's firewall and at your provider, for **TCP and UDP**.
5. **Set up email** under *Settings → Email* so customers receive the link to set their password. Send yourself a test mail.
6. **Adjust the design** under *Settings → Design* – logo, colours, home page – so customers see your brand on their first login.

## Step 2: Create keys in Pterodactyl

- **Application API key** (`ptla_…`) under *Admin → Application API*. Read access is enough for users, nodes, eggs and servers.
- **Client API key** (`ptlc_…`) of a root admin under *Account → API Credentials*. Only needed if the servers' files should be migrated too.

In Pelican the menu items are named similarly. Delete both keys after the migration.

## Step 3: Test run with one server

Start with one of your own test servers or a small customer server.

In NexoraGamePanel under **Administration → Migration**:

1. **Connection:** enter the old panel's address and the keys, click *Check*.
2. **Map nodes:** assign a NexoraGamePanel node to each old node – or "don't import".
3. **Choose servers:** only the one test server.
4. **Options:** include files. Do **not** send emails to customers during the test run yet.
5. **Start migration** – progress is shown live.

Then start the server in the new panel and check:

- Does it start without errors in the console?
- Can you connect from the game using the **new address**?
- Are the world, settings and mods there?

If something is wrong, delete the server in the new panel, adjust the gem or node and run the migration again. A deleted server is imported in full on the next run.

## Step 4: Import all servers

1. Under **Administration → Migration** choose all servers (or go node by node).
2. Turn on **include files** and **emails to customers**.
3. If you use **WHMCS** with the Pterodactyl module, keep **Link with WHMCS** turned on (see below).
4. Start. Imported servers stay **stopped** until you start them.

Tip: with large worlds, go node by node, for example at night when few players are online.

### WHMCS

The Pterodactyl WHMCS module stores the WHMCS service number on every server. With **Link with WHMCS** the migration takes this number along, so WHMCS finds the servers in the new panel again – renewals, suspensions, package changes and "Go to panel" keep working.

1. Upload the bundled module from `integrations/whmcs` to WHMCS and add a server entry for NexoraGamePanel (see the guide in that folder).
2. Import the servers with **Link with WHMCS**.
3. In WHMCS, switch the module of your products to **NexoraGamePanel** under *Module Settings*.

Already migrated without this option? Run the migration again with **all servers** – servers already imported are only linked afterwards, nothing is created twice.

## Step 5: Inform your customers

Every server gets a **new address** (IP and port). The new addresses are listed in the migration log and under *Servers* in the administration. A template for your announcement:

> **We are moving to a new game server panel.**
> On *[date]* between *[time]* and *[time]* all game servers move to our new panel. Your worlds and settings come along.
>
> - You will receive an email with a link to set your password for the new panel.
> - Your server will have a **new address** afterwards. You will find it after logging in to the new panel.
> - The new panel is at *[panel.your-company.com]*.
>
> Questions? Just get in touch.

## Step 6: Switch over

So that no game progress made after copying is lost:

1. Stop the server in the **old** panel.
2. Delete the already imported server in the **new** panel.
3. Run the migration for this server again – now with the latest data.
4. Start the server in the new panel.

With a few small servers you can do it this way from the start: stop all old servers first, then import.

Once all servers are running and your customers can log in, you can shut down the old panel. Delete the API keys from step 2 first.

## Good to know

- **Passwords** cannot be taken from Pterodactyl. Customers set a new password via the link in the email. If a customer didn't get the mail, send it again under *Users → Password link*.
- **Existing accounts:** if the new panel already has an account with the same email, that account is used.
- **Eggs** become gems in the category "Pterodactyl" and can be edited under *Gems*. For many games there are also ready-made bundled gems that you can switch a server to later with a game switch.
- **Files** are packed by Pterodactyl into an archive that NexoraGamePanel streams straight to the node. Large worlds can take a while. If copying fails, the server is removed again so that the next run imports it completely.
- **Subusers, schedules and databases** are created anew in the new panel. Export database contents in the old panel first (e.g. with phpMyAdmin) and import them afterwards.
- **Existing servers without a WHMCS link:** under *Servers* via the slider icon ("Change resources") you can enter the **external ID** by hand, for example `whmcs-service-123` for WHMCS service 123.
