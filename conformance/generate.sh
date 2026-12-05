#!/usr/bin/env sh
# Run through scripts/kit parity regenerate, which selects the pinned PHP image.
set -eu
cd "$(dirname "$0")/php"
composer install --no-interaction --no-progress --prefer-dist --quiet
php generate.php
