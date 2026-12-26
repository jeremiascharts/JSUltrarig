# Laboratorio WL82 y Tank-G V2

Estado del 26 de diciembre de 2026. Pruebas en Linux x64 sin pedalera, sin ASIO, sin Mac ni compilación para Windows. La versión del programa base sigue en 0.3.0. Las huellas de los resultados identifican la compilación de laboratorio.

## Resultado y límites

El [control V099](results/v099.txt) llega a los dos núcleos. Con SARADC instantáneo no se observó DMA durante las primeras 2.000 tandas. Al modelar una demora de 10 µs y usar los búferes ALNK0 programados por V099, el intérprete y el JIT coincidieron en 1.615 controles. Se registraron 18 mitades DMA, 2.304 valores PCM y un reinicio. Las pruebas anteriores con 1 y 40 µs también mostraron actividad. Diez microsegundos es una condición experimental. Se desconoce el valor físico.

La [comparación automática](results/comparison.json) utiliza máquinas nuevas y cinco segundos simulados por ensayo. El [control silencioso](results/silence.txt) y la [entrada de prueba](results/vector.txt) tuvieron 3.309 mitades de DMA, 3.309 interrupciones 11, 423.552 valores PCM y cero accesos DMA inválidos detectados. En el segundo ensayo se inyectaron 4.096 palabras tras dos segundos simulados. La salida cambió 384 valores después del comienzo de la prueba. Hubo 2.048 valores distintos de cero frente a cero en el control. La comparación prueba una respuesta al estímulo en V099. Aún no identifica el efecto aplicado, la frecuencia real, el formato de cada canal ni la latencia física.

**Incidencia abierta en V099.** En ambas pruebas, el emulador registró una lectura de la dirección 4 y una excepción DBG 16 en el ciclo 41.010.553. A los 518 ciclos registró un reinicio de software (causa 64). Luego continuó entregando DMA. Persisten accesos a periféricos sin modelar. Antes de declarar estabilidad se requiere identificar el origen de esa lectura y contrastar el reinicio con una referencia de la placa. Mantener activas las comprobaciones del bus.

**[UltraRig Alpha 14.1](results/alpha14.1.txt) sigue detenido.** Con la entrada hipotética de V099, el intérprete y el modo JIT contabilizan tres instrucciones aparentes y se detienen en 0x02000126. JIT compiló cero. No se observaron escrituras en los grupos vigilados, segundo núcleo ni DMA. La prueba de regresión sólo comprueba que el fallo es reproducible. El resultado no demuestra un defecto del firmware ni la ausencia de una instrucción en el emulador.

El perfil TankGv2 separa la identificación de placa, evita el banco de sintetizador y la matriz de teclas del FM-1 en los puntos adaptados y cuenta accesos e interrupciones. Mantiene supuestos del emulador sobre RAM, identificación de flash, reloj de audio y otros periféricos. Usa 396 MHz supuestos y entradas analógicas neutrales. El modelo dúplex está limitado a la configuración observada CON1=0xd5, con ADR0 como salida y ADR1 como entrada. Comprueba rangos, alineación y separación de ambos búferes dobles. El camino numérico está aislado del monitor ASIO.

## Reproducción con copias locales

Se requiere Linux x64, Rust con Cargo (probado con 1.100.1), Git, Python 3 y los archivos oficiales identificados en el README principal. La preparación valida las fuentes originales y el parche local mediante manifiestos SHA-256. No descarga firmware. Usar una carpeta de resultados nueva por comparación.

```sh
python3 prepare.py
cargo build --release --locked
target/release/js-ultrarig-virtual --wl82
export FM1_V15=/ruta/FM-1_015.fwsc
export TANK_V99=/ruta/TANK-Gv2.fwsc
export UR141=/ruta/a141pub_g_app.bin
cargo test --locked --workspace --release -- --include-ignored
target/release/js-ultrarig-virtual "$TANK_V99"
target/release/js-ultrarig-virtual --validate target/ultra-01 "$UR141" "$TANK_V99"
python3 lab/verify.py "$TANK_V99" target/comparacion-01 --us 10
```

El informe de validación señala si se ejecutó el diagnóstico. La comparación añade v099_response y deja ultrarig_verified en false. Para reproducir el control instantáneo usar `--tank-5s "$TANK_V99" 0`. No se exporta audio ni se conservan imágenes de firmware.

## Programa de referencia

[probe.c](probe.c) es un programa propio para pi32v2 r3. Comprueba el parámetro inicial r0, liberación de CPU1, TIMER5 y tres interrupciones periódicas. El host comprueba tres regiones de memoria. Se ejecuta con intérprete y JIT. La pila y el buzón de prueba son específicos del ensayo. No incluye el cargador de fábrica ni planifica tareas FreeRTOS.

Para comprobar [guest.hex](guest.hex) con los mismos insumos, definir PI32 como la carpeta pi32v2/bin de la [cadena Linux de JieLi 20260730.1](https://jl-update.oss-cn-shenzhen.aliyuncs.com/jieli-linux-toolchains-20260730.1.tar.xz) y WL82 como el directorio [asm del SDK](https://github.com/tuya/TuyaOpen-JieLi/tree/308788adad7b9f40ea7d720f367fa44b386902ea/chip/wl82/AC79_AIoT_SDK/include_lib/driver/cpu/wl82/asm) que contiene WL82.h, csfr.h y hwi.h. Ejecutar `sh lab/build.sh`. El script compara sin reemplazar el archivo. El SHA-256 del paquete de herramientas usado fue `a1545cddbc451a06bac43eb5cd96d831470c42a97c5c0b1f98879a20fc7647bd`.

## Qué falta

Para probar el arranque auténtico se necesita confirmar con el autor el formato ejecutable admitido, el punto de entrada, el mapa de memoria y las condiciones iniciales, o disponer de una compilación de simulación autorizada. El cargador de instalación temporal no demuestra la existencia de un entorno de ejecución local. La prueba mínima del SDK no valida el bootloader ni el planificador de UltraRig. Quedan pendientes el motor original, el editor y las pruebas físicas finales.
