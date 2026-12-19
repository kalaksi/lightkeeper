# Lightkeeper MCP

For downloads and installation instructions, see the [`lightkeeper-mcp` repository](https://github.com/kalaksi/lightkeeper-mcp).

MCP currently requires a standalone `lightkeeper-core`, even when the MCP client runs on the same machine.
The desktop app's embedded backend does not expose the restricted `mcp.sock` socket yet, and MCP does
not use the full-access `core.sock`. In **Preferences > MCP**, enable MCP and configure host access,
then restart `lightkeeper-core`. Core currently accepts up to 8 MCP clients at once. They share the same host
and module policy.

## Client configuration

`lightkeeper-mcp` has no config file of its own. MCP clients start it as a stdio process and pass
settings through environment variables in their `mcpServers` entry.

In **Preferences > MCP**, select **Copy client config...** and paste the snippet into your MCP client's
configuration. Set `command` to the installed binary's path, or use `lightkeeper-mcp` if it's on the
client's `PATH`.

### Local core

Leave `LIGHTKEEPER_MCP_SSH_HOST` unset. Run the MCP client under an account that can access `mcp.sock`;
it should not have access to `core.sock` since that's only for trusted users. Set `LIGHTKEEPER_MCP_SOCKET` only if you need to override the
default path listed below.

### Remote core

Fill in the SSH settings and the absolute path to `mcp.sock` on the core host. If you've already
connected to the core host with Lightkeeper GUI, some fields will be filled in for you.

#### Dedicated account on the core host

Ideally, create a group and user that can reach `mcp.sock` only:

```
groupadd lightkeeper-mcp
useradd -r -m -s /usr/sbin/nologin -g lightkeeper-mcp lightkeeper-mcp
```

The `lightkeeper-core` account owns `mcp.sock`, and the group configured by
`mcp_access.socket_group` (default `lightkeeper-mcp`) has read-write access to it.
With Docker, set the same GID in `group_add` and `LIGHTKEEPER_MCP_SOCKET_GROUP` (see
[docker-compose.yml](../packaging/lightkeeper-core/docker-compose.yml)).

Do not use the core account's primary group.

Optional `~lightkeeper-mcp/.ssh/authorized_keys` hardening for the key used by `lightkeeper-mcp`:

```
restrict,port-forwarding,permitlisten="127.0.0.1:9",command="/usr/sbin/nologin" ssh-ed25519 ...
```

`permitlisten` restricts remote TCP forwarding to `127.0.0.1:9`. Local TCP forwarding remains enabled
because OpenSSH requires it for the socket forwarding used by `lightkeeper-mcp`.

#### SSH authentication and example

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

### Environment variables

| Variable | Required | Description |
| --- | --- | --- |
| `LIGHTKEEPER_MCP_SOCKET` | for remote core; local: optional | Absolute path to `mcp.sock`. Remote: path on the core host. Local default: `$LIGHTKEEPER_DATA_DIR/mcp.sock`, else `$XDG_DATA_HOME/lightkeeper/mcp.sock` (or `$HOME/.local/share/lightkeeper/mcp.sock`). |
| `LIGHTKEEPER_MCP_SSH_HOST` | for remote core | Enables remote mode. SSH hostname or address of the core host. May be automatically filled based on remote core connection settings. |
| `LIGHTKEEPER_MCP_SSH_PORT` | no | SSH port. Default `22`. |
| `LIGHTKEEPER_MCP_SSH_USER` | no | SSH user. Default `lightkeeper-mcp`. |
| `LIGHTKEEPER_MCP_SSH_KEY_FILE` | for remote core | Path to the dedicated private key for that account. |
| `LIGHTKEEPER_MCP_SSH_HOST_KEY` | recommended | Expected host key: OpenSSH `.pub` / known_hosts line, or raw base64. `~/.ssh/known_hosts` is still checked when present. Can be automatically filled based on remote core connection settings and accepted host keys. |
| `LIGHTKEEPER_MCP_SSH_KEY_PASSPHRASE_FILE` | no | File containing the private-key passphrase. Prefer ssh-agent when possible. |
| `LIGHTKEEPER_MCP_SSH_KEY_PASSPHRASE` | no | Passphrase in the environment. Least secure; ignored if the passphrase file is set. |
| `LIGHTKEEPER_MCP_SSH_PASSWORD_FILE` | no | File whose contents are used as the SSH password (fallback after key / agent). |
| `LIGHTKEEPER_DATA_DIR` | no | Used only for the local-mode default socket path. |
