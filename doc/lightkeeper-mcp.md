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

## Client configuration

`lightkeeper-mcp` has no config file of its own. MCP clients start it as a stdio process and pass
settings through environment variables in their `mcpServers` entry.

In Preferences -> MCP, use **Copy client config...** for a ready snippet, then point `command` at the
installed binary and fill in empty fields. If you have connected to the core host with Lightkeeper GUI,
some of the fields have been automatically filled.

`lightkeeper-mcp` will first try the key file (unlocked with the passphrase file/env if set), then
ssh-agent for the matching identity (`<key>.pub`), then the password file.

Example MCP configuration:

```json
{
  "mcpServers": {
    "lightkeeper": {
      "command": "/path/to/lightkeeper-mcp",
      "env": {
        "LIGHTKEEPER_MCP_SSH_HOST": "core-host.invalid",
        "LIGHTKEEPER_MCP_SSH_PORT": "22",
        "LIGHTKEEPER_MCP_SSH_USER": "lightkeeper-mcp",
        "LIGHTKEEPER_MCP_SSH_KEY_FILE": "/path/to/lightkeeper-mcp_ed25519",
        "LIGHTKEEPER_MCP_SOCKET": "/path/to/lightkeeper-core/data/mcp.sock",
        "LIGHTKEEPER_MCP_SSH_HOST_KEY": "ssh-ed25519 AAAA..."
      }
    }
  }
}
```

If `LIGHTKEEPER_MCP_SSH_HOST` is unset, `lightkeeper-mcp` connects to a Unix socket on the local host.

### Environment variables

| Variable | Required | Description |
| --- | --- | --- |
| `LIGHTKEEPER_MCP_SOCKET` | for remote core; local: optional | Absolute path to `mcp.sock`. Remote: path on the core host. Local default: `$LIGHTKEEPER_DATA_DIR/mcp.sock`, else `$XDG_DATA_HOME/lightkeeper/mcp.sock` (or `$HOME/.local/share/lightkeeper/mcp.sock`). |
| `LIGHTKEEPER_MCP_SSH_HOST` | for remote core | Enables remote mode. SSH hostname or address of the core host. |
| `LIGHTKEEPER_MCP_SSH_PORT` | no | SSH port. Default `22`. |
| `LIGHTKEEPER_MCP_SSH_USER` | no | SSH user. Default `lightkeeper-mcp`. |
| `LIGHTKEEPER_MCP_SSH_KEY_FILE` | for remote core | Path to the dedicated private key for that account. |
| `LIGHTKEEPER_MCP_SSH_HOST_KEY` | recommended | Expected host key: OpenSSH `.pub` / known_hosts line, or raw base64. When set, the server key must match. `~/.ssh/known_hosts` is still checked when present. Prefer Copy client config after a successful GUI connection. |
| `LIGHTKEEPER_MCP_SSH_KEY_PASSPHRASE_FILE` | no | File containing the private-key passphrase. Prefer ssh-agent when possible. |
| `LIGHTKEEPER_MCP_SSH_KEY_PASSPHRASE` | no | Passphrase in the environment. Least secure; ignored if the passphrase file is set. |
| `LIGHTKEEPER_MCP_SSH_PASSWORD_FILE` | no | File whose contents are used as the SSH password (fallback after key / agent). |
| `LIGHTKEEPER_DATA_DIR` | no | Used only for the local-mode default socket path. |
