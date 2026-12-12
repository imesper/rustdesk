# Self-hosted RustDesk server (OSS)

Runs your own **hbbs** (ID / rendezvous / hole-punching) + **hbbr** (relay) so
remote-desktop sessions are signalled and relayed through infrastructure **you**
control instead of `rustdesk.com`. Session payload is end-to-end encrypted
(NaCl/curve25519) either way; self-hosting moves the _metadata_ (device IDs,
online status, connection times, source IPs) onto your own box.

```
controlling side ──┐                    ┌── controlled side
                   ▼                    ▼
              your hbbs (rendezvous)  ── assists NAT hole punching
                   │
                   ▼  (only when punching fails)
              your hbbr (relay)  ── bridges the two streams (still E2EE)
```

When hole punching succeeds the session data goes **directly peer-to-peer** and
never touches your server. The relay only carries data when punching fails.

---

## 1. Where to run it

Cloudflare **Free/Pro cannot proxy the raw TCP ports** RustDesk uses
(21116/21117) — that needs Spectrum (a paid tier). So pick one:

- **A. Small VPS + Cloudflare DNS (recommended).** Run this stack on a VPS
  (Hetzner ~€4/mo, Oracle free-tier ARM, etc.). Point a **DNS-only (grey-cloud)**
  record like `rdsv.example.com` at the VPS IP. Simplest, keeps full P2P, and
  Cloudflare still manages your DNS/website. Keep the record grey-cloud — the
  orange cloud would try to proxy HTTP(S) only and break the raw TCP ports.
- **B. Hide the origin IP / host at home: Cloudflare Tunnel + WebSocket mode.**
  See §6. Works on any Cloudflare plan, opens **no** inbound ports, but the
  client must use WebSocket mode, which drops the UDP hole-punch path (sessions
  then ride the relay/tunnel — still E2EE, just not direct P2P).

## 2. Deploy

```bash
cd selfhost
cp .env.example .env      # edit: RELAY, ALWAYS_USE_RELAY, ...
docker compose up -d
docker compose logs -f     # watch hbbs/hbbr come up
```

The first start generates the server keypair in `./data/` (persisted by the
`./data:/data` volume). It is **not** regenerated on restart — back it up.

## 3. Get the key (this is the client "Key")

```bash
cat data/id_ed25519.pub
```

That base64 string is the **ed25519 public key** the clients must trust. On the
client side it goes in **Settings → Network → ID/Relay Server → Key**.
(Verified against the server source: `id_ed25519.pub` holds `base64(public_key)`,
and the client does `decode64` → `sign::PublicKey`, so they match exactly.)

If you'd rather pin your own keypair, set `KEY_PUB`/`KEY_PRIV` in `.env`
(both or neither) and the server uses those instead of generating one.

## 4. Firewall

```bash
sudo ./firewall.sh
```

Opens `21115-21119/tcp` and `21116/udp` with ufw. **Also open them in your
cloud provider's firewall / security group** (the script prints a reminder).

Ports: `21115` NAT-type test · `21116` TCP+UDP rendezvous/hole-punch ·
`21117` relay · `21118/21119` WebSocket (only for web/WS clients).

## 5. Point the client at your server

On each machine (controlling **and** controlled):

1. Install the RustDesk client.
2. **Settings → Network → ID/Relay Server**:
   - **ID Server**: `rdsv.example.com` (your DNS name, or the VPS IP)
   - **Relay Server**: leave empty if hbbr is on the same host (auto-derived)
   - **Key**: the base64 string from `data/id_ed25519.pub`
   - **API Server**: leave empty (OSS hbbs doesn't serve one)

   > **Set the Key.** The client verifies the peer identity the server signs
   > against this root. With the correct Key the session is _secured_ (verified
   > peer identity, trusted-devices works, no warnings). If the Key is empty or
   > wrong the client still connects but flags the session **insecure** and shows
   > an "insecure connection" confirmation prompt on every connect — so pinning
   > the Key is what gives you the verified, MITM-protected session.

3. On the controlled side note the **ID** it shows and set a password.
4. Connect from the controlling side by ID.

P2P then works exactly as the client implements it: both sides register with
your hbbs, a NAT-type test runs, and UDP/TCP hole punching opens a direct path
when the NATs allow it; otherwise hbbr relays. Payload is E2E-encrypted on every
path.

> The OSS server has **no access control / device allow-list** (that's a Pro
> feature). Anyone who learns your server address can attempt to register, and
> anyone with a device ID + password can be connected to. Your controls are:
> keep the address non-public, use strong passwords / 2FA on the controlled
> side, and rely on the client **Key** to prevent rendezvous spoofing (MITM).

## 6. Optional: Cloudflare Tunnel + WebSocket (hide the origin IP)

If you'd rather not expose the VPS/home IP, or you're hosting at home:

1. Run `cloudflared` on the server host and create a public hostname
   `rdsv.example.com` in your Cloudflare tunnel.
2. On clients enable **WebSocket** mode (Settings → Network → "Use WebSocket",
   i.e. `allow-websocket=Y`). The client then connects to
   `wss://rdsv.example.com/ws/id` and `/ws/relay` on port **443**, which
   Cloudflare proxies natively.
3. Route the tunnel to the local hbbs/hbbr WebSocket ports (`21118`/`21119`).

Trade-off: WebSocket mode forces symmetric-NAT handling, so sessions ride the
relay/tunnel rather than hole-punching direct. Content stays E2EE. Use this when
hiding the origin IP matters more than direct P2P.

## 7. Tuning knobs (in `.env`)

| Var                  | Default   | Meaning                                                                      |
| -------------------- | --------- | ---------------------------------------------------------------------------- |
| `RELAY`              | _(empty)_ | Relay address advertised to clients. Empty = auto-derive (same host, 21117). |
| `ALWAYS_USE_RELAY`   | `N`       | `Y` forces every session through the relay (disables P2P).                   |
| `RUST_LOG`           | `info`    | `debug`/`info`/`warn`/`error`.                                               |
| `ENCRYPTED_ONLY`     | `0`       | `1` opts hbbr into key validation.                                           |
| `KEY_PUB`/`KEY_PRIV` | _(unset)_ | Pin your own keypair (both or neither).                                      |

Relay bandwidth/QoS (`SINGLE_BANDWIDTH`, `TOTAL_BANDWIDTH`, …) and the SQLite
path (`DB_URL`) are documented in the server's
[environment-variables doc](https://github.com/rustdesk/rustdesk-server/blob/master/docs/environment-variables.md).

## Notes / gotchas

- **Back up `./data/`** — it holds the keypair and the ID database. Lose it and
  every client's pinned Key stops matching (sessions fall back to the "insecure"
  prompt). Restoring `./data/` restores the exact Key clients expect.
- **The Key is the server's public key.** `id_ed25519` (private) stays on the
  server; `id_ed25519.pub` (base64 public key) is what every client trusts. Only
  someone holding the private key can make the server's signature verify, so keep
  `id_ed25519` secret — it is your root of trust.
- The server binary also contains a daily version-check call to
  `api.rustdesk.com` (log-only). It's cosmetic; block it if you want zero
  outbound from the server.
- Both peers behind the same NAT / same LAN can confuse hole punching on some
  routers; LAN discovery exists for that case.
- Upgrading: `docker compose pull && docker compose up -d`. The keypair in
  `./data/` persists.
