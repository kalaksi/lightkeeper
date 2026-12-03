# Lightkeeper MCP

`lightkeeper-mcp` is an MCP server for AI assistants. It talks to `lightkeeper-core` over a restricted
Unix socket (`mcp.sock`), not full-access `core.sock`.

Enable MCP in Preferences, then restart `lightkeeper-core`.

## Dedicated account on the core host

Ideally, create a group and user that can reach `mcp.sock` only:

```
groupadd lightkeeper-mcp
useradd -r -m -s /usr/sbin/nologin -g lightkeeper-mcp lightkeeper-mcp
```

The group name must match `mcp_access.socket_group` in core config (default `lightkeeper-mcp`).
With Docker, set the same GID in `group_add` and `LIGHTKEEPER_MCP_SOCKET_GROUP` (see
[docker-compose.yml](../packaging/lightkeeper-core/docker-compose.yml)).

Do not use the core account's primary group.

Optional `~lightkeeper-mcp/.ssh/authorized_keys` hardening for the key used by `lightkeeper-mcp`:

```
restrict,port-forwarding,permitlisten="127.0.0.1:9",command="/usr/sbin/nologin" ssh-ed25519 ...
```

`permitlisten` points remote TCP forwarding at an unused port (effectively disabled). Local TCP
forwarding stays enabled, since OpenSSH denies the socket forwarding `lightkeeper-mcp` needs without it.
