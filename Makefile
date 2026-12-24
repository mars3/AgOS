# AgOS, этап 1. Закрыты вехи M0 и M1.
# Цели следующих вех специально завершаются ошибкой.

.PHONY: m0-check m1-check image test run usb test-vm verify-reproducible sbom cve-report bundle sign

m0-check:
	python3 tests/m0_check.py

m1-check: image
	python3 tests/m1_boot.py

test:
	cargo test --locked --manifest-path broker/Cargo.toml

image:
	build/image.sh

run:
	build/run.sh

usb test-vm verify-reproducible sbom cve-report bundle sign:
	@echo "Цель «$@» относится к вехе позже M1 и ещё не сделана." >&2
	@echo "Сейчас проверяются: make m0-check, make m1-check и make test" >&2
	@exit 2
