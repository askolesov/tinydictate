APP := dist/tinydictate.app
# A release build is made with RELEASE=v1.2.3 (or v1.2.3-rc.N; CI does it from the tag): the app then knows its version
# and updates itself. Without it, the build is a development build, which doesn't.
RELEASE ?=
VERSION := $(if $(RELEASE),$(RELEASE:v%=%),$(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml))
# Signed with the tinydictate certificate when its key is in a keychain (releases, and this Mac), so macOS keeps the
# permissions it gave (Accessibility, Microphone) across versions; ad hoc otherwise.
SIGN := $(shell security find-identity -p codesigning 2>/dev/null | grep -q '"tinydictate"' && echo tinydictate || echo -)

.PHONY: app zip install run clean

app:
	./scripts/fetch-engine.sh
	$(if $(RELEASE),TINYDICTATE_RELEASE=$(RELEASE)) cargo build --release --locked
	rm -rf $(APP)
	mkdir -p $(APP)/Contents/MacOS $(APP)/Contents/Resources
	cp bundle/Info.plist $(APP)/Contents/
	cp bundle/tinydictate.icns $(APP)/Contents/Resources/
	plutil -replace CFBundleVersion -string $(VERSION) $(APP)/Contents/Info.plist
	plutil -replace CFBundleShortVersionString -string $(VERSION) $(APP)/Contents/Info.plist
	cp target/release/tinydictate $(APP)/Contents/MacOS/
	codesign --force --sign $(SIGN) --identifier com.askolesov.tinydictate $(APP)

# The release's files: the app zipped, and the checksums the update checks it against.
zip: app
	rm -rf out && mkdir out
	ditto -c -k --keepParent $(APP) out/tinydictate-mac.zip
	cd out && shasum -a 256 tinydictate-mac.zip > checksums.txt

install: app
	pkill -x tinydictate || true
	rm -rf /Applications/tinydictate.app
	cp -R $(APP) /Applications/
	open /Applications/tinydictate.app

run:
	./scripts/fetch-engine.sh
	cargo run --release

clean:
	rm -rf target dist out
