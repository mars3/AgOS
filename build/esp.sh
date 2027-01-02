# Загрузочный раздел: у каждой копии свой UKI и UKI безопасного режима (ADR 0050, 0072).
# Подключается через source из build/image.sh и из tests/uki_boot.sh: проверяется
# тот же код, что собирает образ. Нужны build/common.sh, TOOL и WORK внутри TOOL.
# UKI это один файл EFI с ядром, initramfs и командной строкой. Прошивок и
# драйверов видеокарт в нём нет: они в копии системы и грузятся после перехода.

# Крупнее этого UKI не бывает: на ESP 512 МиБ должны помещаться четыре и запасной.
UKI_MAX_MIB=96

# Что не должно попасть в initramfs: прошивки и драйверы настоящих видеокарт.
check_initramfs() {
	list="$1"
	if grep -E 'firmware/(nvidia|amdgpu|radeon|i915|xe)/|drivers/gpu/drm/(amd|nouveau|radeon|i915|xe)/|/nvidia[^/]*\.ko' "$list" | head -n 5 | grep .; then
		die "в initramfs попали прошивки или драйверы видеокарты: UKI должен оставаться маленьким"
	fi
}

# make_uki <командная строка> <куда внутри WORK>
make_uki() {
	tool_sh "efi-mkuki -c '$1' -r /work/rootfs/etc/os-release \
		-S /work/rootfs/usr/lib/systemd/boot/efi/linuxx64.efi.stub -o /work/$2 \
		/work/rootfs/boot/vmlinuz-lts /work/rootfs/boot/initramfs-lts"
	size=$(stat -c %s "$WORK/$2")
	[ "$size" -le $((UKI_MAX_MIB << 20)) ] || die "$2 занимает $((size >> 20)) МиБ, больше $UKI_MAX_MIB"
	echo "agos: $2 $((size >> 20)) МиБ из $UKI_MAX_MIB"
}

# make_esp_tree <каталог внутри WORK> <добавка к командной строке>
make_esp_tree() {
	tree="$WORK/$1"
	extra="${2:-}"
	tool_sh "apk add --no-cache efi-mkuki" || true
	tool_sh "apk info -e efi-mkuki" >/dev/null || die "не встал efi-mkuki"
	[ -f "$ROOTFS/usr/lib/systemd/boot/efi/linuxx64.efi.stub" ] || die "нет заглушки EFI, пакет systemd-efistub"
	mkdir -p "$tree/EFI/BOOT" "$tree/EFI/systemd" "$tree/loader/entries" "$tree/agos-a" "$tree/agos-b"
	cp "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" "$tree/EFI/BOOT/BOOTX64.EFI"
	cp "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" "$tree/EFI/systemd/systemd-bootx64.efi"
	cat > "$tree/loader/loader.conf" <<'CONF'
timeout 3
editor no
auto-entries no
auto-firmware no
CONF
	common="panic=10 console=ttyS0,115200 console=tty0${extra:+ $extra}"
	# Название латиницей: в шрифте прошивки кириллицы обычно нет. Порядок задаёт
	# sort-key: A, B, безопасный режим. Запись без попыток загрузчик ставит в конец
	# и сам выбирает первую. Строки default в loader.conf быть не должно: она
	# выбирает запись и без попыток (ADR 0023). Ключ записи «uki», а не «efi»:
	# попытки systemd-boot считает только у linux и uki (ADR 0072). Строки options
	# нет: командная строка лежит внутри UKI, и под Secure Boot она подписана.
	for slot in a b; do
		make_uki "agos.slot=$slot $common" "$1/agos-$slot/agos.efi"
		make_uki "agos.slot=$slot agos.safe=1 $common" "$1/agos-$slot/safe.efi"
		cat > "$tree/loader/entries/agos-$slot+1.conf" <<CONF
title AgOS ${slot^^}
sort-key agos-$slot
uki /agos-$slot/agos.efi
CONF
	done
	cat > "$tree/loader/entries/agos-safe.conf" <<'CONF'
title AgOS Safe Mode
sort-key agos-safe
uki /agos-b/safe.efi
CONF
}
