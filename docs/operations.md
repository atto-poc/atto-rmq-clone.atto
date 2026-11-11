# Runbook (reference only)

Run the temporary protocol probe from `reference/go`:

```sh
go test -race ./...
go run . -listen 127.0.0.1:5672
```

Use a local AMQP 0-9-1 client, username/password `guest`/`guest`, virtual host `/`, with default exchange and non-durable named queues. `RMQ_USER` and `RMQ_PASS` override the loopback-only test credentials.

There is no durable persistence, no TLS, no authorization, no distributed quorum, no management UI and no service-level guarantee. An external bind is rejected. This is not a deployable broker yet. Do **not** advertise RabbitMQ feature compatibility beyond the evidence in `docs/amqp-compatibility.md`.

The Compose example is intentionally loopback only and does not claim native AttoLang execution. Before any live deployment, replace the host reference with a native source-backed Atto server, add authentication and TLS, durable queue recovery, resource alarms, and independently verified end-to-end tests.
