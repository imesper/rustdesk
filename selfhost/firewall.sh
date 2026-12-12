#!/usr/bin/env bash
# Open the RustDesk server (hbbs/hbbr) ports with ufw.
#
#   21115/tcp            NAT type test
#   21116/tcp + /udp     ID / rendezvous / hole punching
#   21117/tcp            relay
#   21118/tcp            WebSocket rendezvous (optional; remove if unused)
#   21119/tcp            WebSocket relay      (optional; remove if unused)
#
# Run as root / with sudo. ufw "allow" is idempotent, so this is safe to re-run.
set -euo pipefail

if ! command -v ufw >/dev/null 2>&1; then
    echo "ufw not found. Install it (apt install ufw) or open these ports in your" >&2
    echo "host firewall / cloud security group instead:" >&2
    echo "  tcp 21115-21119, udp 21116" >&2
    exit 1
fi

echo "Allowing RustDesk server ports..."
ufw allow 21115:21119/tcp
ufw allow 21116/udp

# Make sure ufw is actually enabled (this script does not enable it for you if
# it was off, to avoid locking yourself out of an unconfigured host).
if ! ufw status | grep -q "Status: active"; then
    echo
    echo "WARNING: ufw is not active. Run 'sudo ufw enable' when ready."
else
    echo
    ufw status numbered
fi

cat <<'NOTE'

Reminder: a cloud provider firewall / security group sits in front of the host.
You must also allow the same ports there:
  - Hetzner Cloud: Firewalls -> inbound rules (TCP 21115-21119, UDP 21116)
  - AWS:            Security Group inbound rules
  - Oracle Cloud:   Security List / NSG ingress rules
  - GCP:            VPC firewall rules
NOTE
