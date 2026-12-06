#!/usr/bin/env bash
# Backup restore drill (release gate).
#
# Restores a database backup into a throwaway Postgres container and checks
# it against the live database:
#   - every live table exists in the restored copy, with its row count
#     (counts may differ a little: the live database kept working after the
#     backup was taken);
#   - the restored copy has the same latest migration as the live database.
# It prints how long the restore took.
#
# The throwaway container has no network, uses the same image as the stack,
# and is removed when the drill ends. The live database is only read.
#
# Usage: scripts/restore-drill.sh [backup.dump]
#   Without a file, a fresh backup is taken first (into $BACKUP_DIR,
#   default ~/dhabok-backup) and that one is restored.
#
# Environment: PROJECT (compose project, default dhabok), DOCKER (default
# "sudo docker"), PG_USER / PG_DB (default dhabok).

set -euo pipefail

PROJECT=${PROJECT:-dhabok}
DOCKER=${DOCKER:-sudo docker}
PG_USER=${PG_USER:-dhabok}
PG_DB=${PG_DB:-dhabok}
BACKUP_DIR=${BACKUP_DIR:-$HOME/dhabok-backup}
LIVE="${PROJECT}-postgres-1"
DRILL="${PROJECT}-restore-drill-$$"

image=$($DOCKER inspect --format '{{.Config.Image}}' "$LIVE")
live_psql() { $DOCKER exec -i "$LIVE" psql -U "$PG_USER" -d "$PG_DB" -XAtq "$@"; }

dump=${1:-}
if [[ -z $dump ]]; then
  mkdir -p "$BACKUP_DIR"
  dump="$BACKUP_DIR/${PROJECT}-drill-$(date +%Y%m%d-%H%M%S).dump"
  echo "Taking a fresh backup: $dump"
  $DOCKER exec "$LIVE" pg_dump -U "$PG_USER" -d "$PG_DB" -Fc >"$dump"
fi
[[ -s $dump ]] || { echo "Backup file is missing or empty: $dump" >&2; exit 1; }
echo "Backup: $dump ($(du -h "$dump" | cut -f1))"

cleanup() { $DOCKER stop "$DRILL" >/dev/null 2>&1 || true; }
trap cleanup EXIT

echo "Starting a throwaway database ($image, no network)…"
$DOCKER run -d --rm --name "$DRILL" --network none \
  --label "com.dhabok.purpose=restore-drill" \
  -e POSTGRES_PASSWORD="drill-$RANDOM$RANDOM" -e POSTGRES_USER=drill -e POSTGRES_DB=drill \
  "$image" >/dev/null
for _ in $(seq 60); do
  $DOCKER exec "$DRILL" pg_isready -U drill -d drill -q 2>/dev/null && break
  sleep 1
done
# The init scripts restart Postgres once; wait for the final server.
sleep 2
$DOCKER exec "$DRILL" pg_isready -U drill -d drill -q

# The application roles exist in the restored cluster too, as in production.
for role in $(live_psql -c "SELECT rolname FROM pg_roles WHERE rolname LIKE 'dhabok%' ORDER BY 1"); do
  $DOCKER exec "$DRILL" psql -U drill -d drill -XAtq -c "CREATE ROLE \"$role\"" >/dev/null
done

echo "Restoring…"
start=$(date +%s.%N)
$DOCKER exec -i "$DRILL" pg_restore -U drill -d drill --exit-on-error --single-transaction <"$dump"
seconds=$(echo "$(date +%s.%N) - $start" | bc)

drill_psql() { $DOCKER exec -i "$DRILL" psql -U drill -d drill -XAtq "$@"; }

count_sql="SELECT format('%s|%s', c.relname,
             (xpath('/row/n/text()', query_to_xml(format('SELECT count(*) AS n FROM public.%I', c.relname), false, true, '')))[1]::text)
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
            WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p') ORDER BY 1"
migration_sql="SELECT max(version) FROM _sqlx_migrations WHERE success"

declare -A live_rows
while IFS='|' read -r t n; do live_rows[$t]=$n; done < <(live_psql -c "$count_sql")
declare -A drill_rows
while IFS='|' read -r t n; do drill_rows[$t]=$n; done < <(drill_psql -c "$count_sql")

failed=0
printf '\n%-40s %12s %12s\n' "table" "live" "restored"
for t in $(printf '%s\n' "${!live_rows[@]}" | sort); do
  r=${drill_rows[$t]:-MISSING}
  mark=""
  if [[ $r == MISSING ]]; then mark="  <- missing"; failed=1
  elif [[ $r != "${live_rows[$t]}" ]]; then mark="  (changed since the backup)"; fi
  printf '%-40s %12s %12s%s\n' "$t" "${live_rows[$t]}" "$r" "$mark"
done

live_mig=$(live_psql -c "$migration_sql")
drill_mig=$(drill_psql -c "$migration_sql")
echo
echo "Latest migration: live $live_mig, restored $drill_mig"
[[ $live_mig == "$drill_mig" ]] || { echo "Migration versions differ"; failed=1; }
echo "Tables: ${#live_rows[@]} live, ${#drill_rows[@]} restored"
printf "Restore took %.2f s\n" "$seconds"

if [[ $failed == 0 ]]; then echo "RESTORE DRILL PASSED"; else echo "RESTORE DRILL FAILED"; exit 1; fi
