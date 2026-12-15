APP := dist/tinydictate.app
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)

.PHONY: app install run clean

app:
	./scripts/fetch-engine.sh
	cargo build --release --locked
	rm -rf $(APP)
	mkdir -p $(APP)/Contents/MacOS $(APP)/Contents/Resources/models
	cp bundle/Info.plist $(APP)/Contents/
	plutil -replace CFBundleVersion -string $(VERSION) $(APP)/Contents/Info.plist
	plutil -replace CFBundleShortVersionString -string $(VERSION) $(APP)/Contents/Info.plist
	cp target/release/tinydictate $(APP)/Contents/MacOS/
	cp $(filter-out %.tmp,$(wildcard models/*)) $(APP)/Contents/Resources/models/
	codesign --force --sign - --identifier com.askolesov.tinydictate $(APP)

install: app
	pkill -x tinydictate || true
	rm -rf /Applications/tinydictate.app
	cp -R $(APP) /Applications/
	open /Applications/tinydictate.app

run:
	./scripts/fetch-engine.sh
	cargo run --release

clean:
	rm -rf target dist
