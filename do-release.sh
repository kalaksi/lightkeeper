#!/usr/bin/env bash
set -euo pipefail

new_version=$1
version_only=${new_version#*v}
minor_version=${new_version%.*}
new_date=$(date +%Y-%m-%d)

cd "$(dirname "$0")"

if [ ! -z "$(git status -s)" ]; then
    echo "Uncommitted changes, aborting"
fi

echo -e "\n* Updating Cargo.toml..."
# Only the [package] version (first match); do not touch dependency version pins.
sed -i '0,/^version = "/s|^version = ".*"|version = "'"$version_only"'"|' Cargo.toml

echo -e "\n* Updating Fedora spec and Debian changelog..."
rpm_cl_date=$(LC_TIME=C date +"%a %b %e %Y")
sed -i 's/^Version:.*/Version:        '"$version_only"'/' packaging/fedora/lightkeeper.spec
sed -i '/^%changelog$/a\
* '"${rpm_cl_date}"' kalaksi <kalaksi@users.noreply.github.com> - '"${version_only}"'-1\
  - New upstream release' packaging/fedora/lightkeeper.spec
deb_when=$(date -R)
sed -i "1i\\
lightkeeper (${version_only}-1) forky; urgency=medium\\
\\
  * New upstream release.\\
\\
 -- kalaksi <kalaksi@users.noreply.github.com>  ${deb_when}" packaging/debian/debian/changelog

echo "Doing a test build..."
# Test build and update cargo.lock (release profile so tests do not rebuild in debug)
# export QMAKE="/usr/lib/qt6/bin/qmake"
cargo test --release

echo -e "\n* Updating NOTICES..."
cargo tree --format '{p} {l}' --prefix none \
    | grep -v '(\*)$' \
    | grep -v '^lightkeeper ' \
    | sed 's/ (proc-macro)//' \
    | sort -u > NOTICES

# Make sure all QML files are defined in resources
qml_files=$(find src/frontend/qt/qml \( -name '*.qml' -or -name '*.js' \) | sed 's/^src\/frontend\/qt\/qml\///')
for f in $qml_files; do
    if ! grep -F -q "\"$f\"" "src/frontend/qt/resources_qml.rs"; then
        echo "File $f not found in QML resource file"
        exit 1
    fi
done

pushd flatpak &>/dev/null

echo -e "\n* Updating flatpak cargo-source and metainfo files..."
python3 ./flatpak-cargo-generator/flatpak-cargo-generator.py ../Cargo.lock -o cargo-sources.json
sed -i '/<releases>$/a \    <release version="'$version_only'" date="'$new_date'">'"\n      <description>\n        <ul>\n        </ul>\n      </description>\n    </release>" io.github.kalaksi.Lightkeeper.metainfo.xml

read -p "Edit metainfo now by pressing enter" _temp
$EDITOR io.github.kalaksi.Lightkeeper.metainfo.xml
xmllint io.github.kalaksi.Lightkeeper.metainfo.xml >/dev/null

echo -e "\n* Committing changes..."
git commit -a -m "Prepare for version $new_version"
git push

echo -e "\n* Creating a git tag..."
git tag -a "$new_version" -m "Version $new_version"
git push origin "$new_version"

# Read qml-lighthouse-components submodule commit for pinning in the Flatpak manifest.
qml_lighthouse_components_commit=$(git -C .. submodule status -- third_party/qml-lighthouse-components | awk '{print $1}' | tr -d '+-')

echo -e "\n* Updating io.github.kalaksi.Lightkeeper.yml..."
sed -ri 's|(\s+url: https://github.com/kalaksi/lightkeeper/archive/refs/tags/).*|\1'$new_version'.tar.gz|' io.github.kalaksi.Lightkeeper.yml
new_checksum=$(wget -qO- "https://github.com/kalaksi/lightkeeper/archive/refs/tags/$new_version.tar.gz"|sha256sum|cut -f 1 -d ' ')
sed -ri '/url: https:\/\/github.com\/kalaksi\/lightkeeper\/archive/{n;s/(\s+sha256: ).*/\1'$new_checksum'/}' io.github.kalaksi.Lightkeeper.yml
sed -ri '/- name: qml-lighthouse-components/{:a;n;/commit:/{s/(commit: ).*/\1'"$qml_lighthouse_components_commit"'/;b};ba}' io.github.kalaksi.Lightkeeper.yml
git commit -a -m "Update flatpak manifest for $new_version"
git push

popd &>/dev/null

if [ -d ../io.github.kalaksi.Lightkeeper ]; then
    echo -e "\n* Updating flatpak-repo"

    cd ../io.github.kalaksi.Lightkeeper

    current_branch=$(git branch --show-current)
    if [ $current_branch != $minor_version ]; then
        git checkout master
        git pull
        # Will fail if branch already exists.
        git checkout -b $minor_version
    else
        git checkout master
        git pull
        git checkout $minor_version
        git rebase master
    fi

    cp -v ../lightkeeper/flatpak/cargo-sources.json .
    cp -v ../lightkeeper/flatpak/io.github.kalaksi.Lightkeeper.yml .
    # Pushing the changes has to be done manually
    git commit -a -m "Update to version $version_only"

    cd -
fi
