# connect — a TCP connection on stdio

## Synopsis

```
connect HOST:PORT
connect --listen PORT
```

## Description

`connect` opens a TCP connection to HOST:PORT, HOST a dotted quad or a name (its first address is
used), or waits for one on PORT. What arrives is written as lines of text.

**With something piped in**, its text is sent, a line each, and the writing half is then shut: the
peer reads its end, and `connect` goes on reading until the peer's. **With nothing piped in**,
nothing is sent and nothing is shut, and `connect` reads until the peer ends or it is stopped.

A partial line is kept until its newline arrives, or until the peer ends.

**Listening needs the `net-listen` grant**: run it with `with admin`. It says it is listening, takes
the first connection and says who it came from; a second is not taken. Ctrl-C ends a wait, a read
or a send the peer is not reading.

## Options

- `--listen PORT`: wait for a connection on PORT, 1 to 65535, instead of making one.
- `--help`: show the usage and exit.
- `--version`: show the version and exit.

## Output

Text: a line for each line the peer sent.

## Exit status

0 when the peer ended the connection, or it was stopped with Ctrl-C. 1 when the connection could
not be made (refused, unreachable, no answer within 35 seconds, the name unresolved), `--listen`
was refused for the grant or the port, or the connection failed. 2 for an option it does not know,
anything but exactly one of HOST:PORT and `--listen PORT`, or a port outside 1 to 65535.

## Examples

```
connect 10.0.2.2:7                              # read what it says
echo hello | connect 10.0.2.2:7                 # send a line, read the reply
with admin connect --listen 8080                # take one connection on 8080
```

## See also

`net(1)`, `lookup(1)`, `ping(1)`, `with(1)`
