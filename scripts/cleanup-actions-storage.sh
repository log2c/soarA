#!/usr/bin/env bash
# Prune GitHub Actions cache/artifact storage so the repo stays within free quotas.
set -euo pipefail

repo="${GH_REPO:?GH_REPO is required}"
: "${GH_TOKEN:?GH_TOKEN is required}"

# Rust cache keys end with <rustc-hash>-<lockfile-hash>. Group by the remaining
# prefix (target + variant) and keep only the newest cache in each group.
stale_caches="$(
  gh cache list --repo "$repo" --limit 100 --json id,key,createdAt \
    --jq 'sort_by(.createdAt)
          | group_by(.key | split("-") | .[:-2] | join("-"))
          | map(sort_by(.createdAt) | .[0:-1])
          | add // []
          | .[].id'
)"
for id in $stale_caches; do
  gh cache delete "$id" --repo "$repo"
done

# Release artifacts are consumed by create-release within minutes.
max_age_days="${ARTIFACT_MAX_AGE_DAYS:-2}"
cutoff="$(date -u -d "${max_age_days} days ago" +%Y-%m-%dT%H:%M:%SZ)"
stale_artifacts="$(
  gh api --paginate "repos/$repo/actions/artifacts" \
    --jq ".artifacts[] | select(.created_at < \"$cutoff\") | .id"
)"
for id in $stale_artifacts; do
  gh api -X DELETE "repos/$repo/actions/artifacts/$id" >/dev/null
done
