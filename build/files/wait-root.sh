
	# AgOS: флешка на настоящем ПК появляется через несколько секунд, а
	# nlplug-findfs столько не ждёт. Ищем её заново, пока не появится.
	agos_try=0
	until findfs "$KOPT_root" > /dev/null 2>&1 || [ "$agos_try" -ge 60 ]; do
		[ $((agos_try % 5)) = 0 ] && echo "agos: жду флешку, $agos_try с" > /dev/kmsg
		agos_try=$((agos_try + 1))
		sleep 1
		timeout 20 nlplug-findfs -p /sbin/mdev "$KOPT_root" > /dev/null 2>&1
	done
