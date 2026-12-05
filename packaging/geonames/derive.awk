# SPDX-License-Identifier: AGPL-3.0-only
#
# Derives Photos' gazetteer from GeoNames' dump: countries, first-level
# regions, and every populated place of 1,000 people or more, one per line.
# `cargo xtask model-fetch` and the flake's `photos-models` both run it:
#
#   unzip -p cities1000.zip | awk -f derive.awk countryInfo.txt admin1CodesASCII.txt - > places.tsv
#
# Output lines, tab-separated:
#   C  <country code>  <name>
#   A  <country code>.<region code>  <name>
#   P  <geonames id>  <latitude>  <longitude>  <country code>.<region code>  <name>  <population>
# Coordinates keep four decimals, about 11 m.

BEGIN {
    FS = "\t"
    OFS = "\t"
    print "# Places from GeoNames (https://www.geonames.org), CC BY 4.0."
    print "# Derived by packaging/geonames/derive.awk; see packaging/photo-models.toml."
}

# countryInfo.txt: ISO code, then the name in the fifth column.
FILENAME ~ /countryInfo/ {
    if ($0 !~ /^#/ && $1 != "") print "C", $1, $5
    next
}

# admin1CodesASCII.txt: `CC.code`, then the name.
FILENAME ~ /admin1Codes/ {
    if ($1 != "") print "A", $1, $2
    next
}

# cities1000.txt. Sections of places, and historical, abandoned or
# destroyed ones, never name where a photo was taken.
$7 == "P" && $8 !~ /^PPL(X|H|Q|W|CH)$/ {
    printf "P\t%s\t%.4f\t%.4f\t%s.%s\t%s\t%d\n", $1, $5, $6, $9, $11, $2, $15
}
