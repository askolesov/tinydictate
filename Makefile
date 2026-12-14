APP := dist/tinydictate.app

.PHONY: app install run clean

app:
	./scripts/fetch-engine.sh
	cargo build --release --locked
	rm -rf $(APP)
	mkdir -p $(APP)/Contents/MacOS $(APP)/Contents/Resources/models
	cp bundle/Info.plist $(APP)/Contents/
	cp target/release/tinydictate $(APP)/Contents/MacOS/
	cp $(addprefix models/,en-ru-uk.tzf silero_vad.onnx tinypar.tpar) $(APP)/Contents/Resources/models/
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
