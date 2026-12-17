# service-portfolio

Owns the portfolio tables in the shared `yield_sync_v1` database:

- `portfolio`, `portfolio_allocation_sector`, `position`
- the `before_insert_position` / `before_update_position` triggers (a portfolio's positions can't add up to more than
  100%)
- the `v_position_detail` view

For now it only creates and migrates these. The portfolio logic and routes still live in server and move here later;
server will forward to it after checking the user's login.

## Who owns which tables

Every Yield Sync service shares one MySQL 8 database (`yield_sync_v1`). Each service creates and changes only its own
tables, listed here. It can read the others, but never changes them.

| Service | Owns |
|---|---|
| server | `user`, `user_recovery`, `user_verification` |
| service-asset | `asset`, `sector`, `industry` |
| service-security | `security`, `security_profile`, `security_exchange_ticker`, `security_estimated_earnings_and_revenue`, `filing`, the `filing_*` tables, `sec_filing_info`, `sec_submission_file_hash`, and the `v_asset_security`, `v_security_*` and `v_stock` views |
| service-cryptocurrency | `cryptocurrency`, `cryptocurrency_platform`, `query_cryptocurrency`, the `v_asset_cryptocurrency` view and the `create_cryptocurrency` procedure |
| service-portfolio | `portfolio`, `portfolio_allocation_sector`, `position`, its triggers and the `v_position_detail` view |
| service-candle | `asset_candle` and the `v_candle_*` views |

The code that actually creates each service's tables is its migrations file.

## Deploy order

Its tables and view point at tables other services own, so deploy it after them:

1. server (`user`)
2. service-asset (`asset`, `sector`)
3. service-security (`security`, `security_exchange_ticker`)
4. service-cryptocurrency (`cryptocurrency`)
5. service-portfolio

If any of those tables are missing, it exits with an error that lists them.

## What it does on start

1. Checks the tables above exist.
2. Runs its migrations (`src/schema.rs`) that haven't run yet, recorded in `service_portfolio_schema_migration`.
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
