# portfolio-service

Owns the portfolio tables in the shared `yield_sync_v1` database:

- `portfolio`, `portfolio_allocation_sector`, `position`
- the `before_insert_position` / `before_update_position` triggers (a portfolio's positions can't add up to more than
  100%)
- the `v_position_detail` view

For now it only creates and migrates these. The portfolio logic and routes still live in server and move here later;
server will forward to it after checking the user's login.

## Deploy order

Its tables and view point at tables other services own, so deploy it after them:

1. server (`user`)
2. asset-service (`asset`, `sector`)
3. security service (`security`, `security_exchange_ticker`)
4. cryptocurrency-service (`cryptocurrency`)
5. portfolio-service

If any of those tables are missing, it exits with an error that lists them.

## What it does on start

1. Checks the tables above exist.
2. Runs its migrations (`src/schema.rs`) that haven't run yet, recorded in `portfolio_service_schema_migration`.
   Every statement in `0001_initial_tables` is `IF NOT EXISTS`, so on a database that already has these tables it
   changes nothing.
3. Drops and recreates `v_position_detail`.

## API

### `GET /health`

Returns `ok`.

## Configuration

See `.env.example`.

| Variable | Required | |
|---|---|---|
| `APP__DATABASE__URL` | yes | e.g. `mysql://user:password@host:3306/yield_sync_v1` |
| `PORT` | no | Defaults to `8080` |

## Tests

The database tests are ignored by default. Point `APP__DATABASE__URL` at a scratch database where the other services
have already set up their tables, then run:

```sh
cargo test -- --include-ignored --test-threads=1
```
