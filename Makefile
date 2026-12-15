APP := dist/tinydictate.app
# A release build is made with RELEASE=v1.2.3 (or v1.2.3-rc.N; CI does it from the tag): the app then knows its version
# and updates itself. Without it, the build is a development build, which doesn't.
RELEASE ?=
VERSION := $(if $(RELEASE),$(RELEASE:v%=%),$(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml))

.PHONY: app zip install run clean

app:
	./scripts/fetch-engine.sh
	$(if $(RELEASE),TINYDICTATE_RELEASE=$(RELEASE)) cargo build --release --locked
	rm -rf $(APP)
	mkdir -p $(APP)/Contents/MacOS
	cp bundle/Info.plist $(APP)/Contents/
	plutil -replace CFBundleVersion -string $(VERSION) $(APP)/Contents/Info.plist
	plutil -replace CFBundleShortVersionString -string $(VERSION) $(APP)/Contents/Info.plist
	cp target/release/tinydictate $(APP)/Contents/MacOS/
	codesign --force --sign - --identifier com.askolesov.tinydictate $(APP)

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
