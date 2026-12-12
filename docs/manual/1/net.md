# net — show the network interfaces

## Synopsis

```
net
```

## Description

`net` shows each network interface the machine has, and what it has been given: its link, its
address, its router and DNS servers and how long the lease is good for. It reads
`/dev/net/interfaces.tsm`, the network stack's own table, and writes it as it is.

Without a network stack in the session there is nothing at `/dev/net`, and `net` says so.

## Options

- `--help`: show the usage and exit.
- `--version`: show the version and exit.

`net` takes no other option and no operand.

## Output

`Table<{name, mac, link, speed, duplex, changes, state, address, router, dns, lease}>`

A row for each interface, the stack's schema and rows unchanged.

## Exit status

0 when the table was written. 1 when there is nothing at `/dev/net`, or the table did not decode.
2 for an option it does not know, or an operand.

## Examples

```
net                          # every interface
net | sort name                 # in name order
```

## See also

`lookup(1)`, `ping(1)`, `connect(1)`
