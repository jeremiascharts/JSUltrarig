# JS UltraRig Virtual · 0.3.0

**Diagnóstico portátil para Windows 11 x64. El firmware UltraRig Alpha 14.1 aún no arranca.** Las salidas sólo se abren al confirmar el monitor seco. Es un proyecto independiente y privado para evaluar si se puede ejecutar el firmware auténtico de una Tank-G V2 sin pedalera en un Acer Intel con unos 8 GB de RAM y una M-Audio AIR 192.

## Estado del código de laboratorio

El [ensayo WL82 del 26 de diciembre](lab/README.md) añade un perfil experimental Tank-G V2, pruebas de interrupciones y una comparación de entrada y salida con el firmware de fábrica V099. Alpha 14.1 sigue detenido antes de inicializar el audio. Los cambios están en el código fuente. El ZIP 0.3.0 anterior permanece sin cambios.

## Novedades de 0.3.0

El informe compara PC, instrucciones y 16 registros generales por núcleo, mitades DMA, cantidad de valores PCM y reinicios al final de cada tanda de hasta 50.000 instrucciones solicitadas. Indica la primera tanda con diferencias, incluso si los contadores vuelven a coincidir después. No garantiza equivalencia entre controles ni compara toda la memoria. Los resultados de firmware de la tabla son históricos de 0.2.0.

**Núcleo y DMA** añade una comprobación numérica de 25 combinaciones de formatos sin dispositivo. **Monitor seco** abre una entrada y un par estéreo a 48 kHz durante unos 30 segundos. Admite PCM little-endian de 16, 24, 32 y 24 en 32 bits y float32, con formato común en ambas salidas. Calcula el tiempo máximo del procesamiento local y cuántas veces superó el período. El informe no mide latencia acústica.

Antes de confirmar, baja el volumen, usa auriculares, desactiva monitoreo directo y evita entradas de retorno. Elige entrada de instrumento y par de salida. La ganancia crece desde silencio hasta 1/8 en 20 ms. **Parar** o CC 120 en el puerto MIDI elegido detiene el monitor. Ante cambio de configuración, repite la prueba después de estabilizar el controlador. La ruta seca nunca se activa al abrir firmware. No hay guardado de audio ni reinicio automático de la escucha.

## Referencias de 0.2.0

El nuevo cargador permite comparar el estado de arranque del FM-1, el firmware de fábrica de la Tank-G V2 y la partición de UltraRig. Cada ensayo usa una máquina nueva, primero con intérprete y después con JIT solicitado. [El registro completo](RESULTADOS.txt) contiene los contadores, la dirección final y las huellas de los archivos. Podrás consultar los resultados sin ejecutar el programa ni disponer de ninguno de los firmwares.

| Imagen | Desde el inicio de la ventana XIP | Sólo con la entrada de fábrica | Entrada y estado de arranque de referencia |
| --- | --- | --- | --- |
| FM-1 V015 | 0 instrucciones | 260 reinicios, sin DMA | Dos núcleos, 16 mitades de búfer y 2.048 valores PCM |
| Tank-G V2 V099 | 0 instrucciones | 254 reinicios, sin DMA | 99.997.015 instrucciones de CPU0, 1.212.479 de CPU1, 0 reinicios, sin DMA observado |
| UltraRig Alpha 14.1 V2 | 0 instrucciones | 3 instrucciones, error de decodificación | 3 instrucciones, mismo error en 0x02000126, sin CPU1 ni DMA |

Los dos paquetes de fábrica declaran la misma entrada en esta versión del lector. Se usó la de V099 como hipótesis para UltraRig. La partición publicada para UltraRig ocupa 655.360 bytes en el intervalo de flash [0x4000, 0xA4000). El programa verifica su identidad y la copia sin cambios a la memoria virtual. No genera un firmware combinado en disco. La prueba compara el primer byte de la ventana de ejecución, la entrada de referencia y la preparación del emulador a partir del paquete de fábrica. Las imágenes de fábrica pasan por el lector oficial del proyecto fm1-emu. La partición suelta de UltraRig carece de esa envoltura.

El perfil de prueba usa 240 MHz para FM-1 y 396 MHz para Tank-G, tomando como referencia el manifiesto de UltraRig. No es una medición de la frecuencia del firmware V099. Se mantienen los periféricos virtuales del FM-1. El modelo no reproduce una Tank-G completa ni ejecuta su ROM de arranque. Cada corrida solicita como máximo 2.000 tandas de 50.000 instrucciones del núcleo principal. Puede terminar antes por un error, por cancelación o al detectar el segundo núcleo activo y al menos 16 mitades de DMA con datos PCM. La actividad de DMA no garantiza una señal audible. Tampoco se descarta que la Tank-G use otro periférico de audio.

**Conclusión experimental.** Recuperar el estado de fábrica cambió la ejecución de los dos controles. Aplicarlo a UltraRig no superó el fallo. Tres instrucciones contabilizadas podrían corresponder a datos interpretados como código. El JIT no alcanzó a compilar ninguna de ellas. El resultado no determina la causa del fallo y no permite calcular el rendimiento del Acer.

### Archivos verificados por tamaño y SHA-256

- [FM-1 V015 del SDK de M-VAVE](https://github.com/m-vave/fm1_open/blob/b108106635303cba1303393f4bb7e387c41e5ded/sdk/firmware/FM-1_015.fwsc), control de referencia.
- [Tank-G V2 V099 de M-VAVE](https://www.m-vave.com/download), paquete TANK-Gv2.fwsc. La versión ofrecida en el sitio puede cambiar.
- [UltraRig Alpha 14.1](https://github.com/manuaguirre9/ultrarig/releases/tag/alpha14.1), archivo a141pub_g_app.bin de Tank-G V2. SHA-256 del paquete Linux x64 utilizado para el ensayo `0443fa2cb591df2ed7c834d14eff08586ba71d0ea8ede7587a95a0b0e5ef28e0`.

## Qué falta para tocar

El Intel x64 necesita traducir la arquitectura pi32v2 y reproducir los periféricos del equipo. El emulador de FM-1 aporta CPU, memoria y periféricos de otro producto con el mismo chip. El SDK de un chip puede servir para compilar código fuente destinado a ese chip. El binario de actualización por sí solo no aporta ese código ni convierte el DSP en una aplicación de Windows.

Para comprobar el arranque auténtico necesitamos una vía documentada y autorizada por el autor, por ejemplo una compilación para simulación con punto de entrada, estado inicial, mapa de memoria y requisitos de la placa. Quedan por validar la entrada y salida de audio de la Tank-G, interrupciones, temporizadores, persistencia, controles y comunicación con el editor. La interfaz original depende de la comunicación con el equipo. Aún no hay integración con ella, efectos NAM, IR, presets, escenas ni control remoto.

El objetivo de rendimiento es sostener la cadena real sin cortes a 48 kHz y medir latencia física y carga en el Acer con la AIR 192. Un búfer de 128 muestras da 2,67 ms por entrega. Incluso con margen de CPU, los límites internos de una versión de firmware pueden seguir vigentes. Cualquier ampliación depende del diseño y de la autorización del autor.

## Uso opcional en el Acer al realizar las pruebas físicas

1. Extrae el ZIP completo. Abre JS-UltraRig-Virtual.exe desde la carpeta. Es una compilación sin firma digital. No requiere instalar Rust, Python ni una pedalera. El programa no ejecuta el instalador de UltraRig ni escribe en una pedalera.
2. El registro muestra el procesador y la memoria que detecta Windows. **Núcleo y DMA** comprueba una lectura de RAM y un salto en un bucle sintético, luego dos mitades de 64 cuadros del DMA de FM-1 con datos de prueba en memoria. Este ensayo no usa la interfaz ni mide efectos.
3. **Abrir .fwsc o .bin** admite los dos paquetes de fábrica y la partición de UltraRig. Con el .bin solo se prueba el primer byte. **Comparar V099** pide primero el .bin de UltraRig y después TANK-Gv2.fwsc. Así se ejecutan las tres pruebas con la partición. Puedes detenerlas con **Parar**. Las demás funciones están disponibles sin firmware.
4. Para **Medir**, usa el controlador ASIO de 64 bits del modelo exacto de AIR 192. El sufijo del modelo queda por confirmar. Conecta el instrumento a su entrada y elige el canal correspondiente. Configura 48 kHz desde el panel del fabricante. Empieza con el búfer preferido del controlador. Prueba 128 y 64 si los admite. Si la interfaz está ocupada, cierra las otras aplicaciones de audio. Si instalas un controlador nuevo, vuelve a abrir el programa.
5. Toca durante cinco segundos. Puedes pulsar **Parar**. La aplicación lee una entrada, calcula el pico y descarta las muestras. No graba audio. Si se escucha señal directa, revisa la monitorización de la interfaz. Un pico próximo a 0 dBFS indica poco margen. Cero entregas indica que el controlador no entregó datos. El informe muestra las latencias declaradas si están disponibles y cuenta intervalos mayores al doble del período. Esos intervalos sugieren irregularidad, sin demostrar pérdida de audio. La latencia real de ida y vuelta requiere una medición física independiente.
6. El monitor MIDI permite ver el último mensaje de canal, incluidos CC y cambios de programa. Selecciona **Desconectado** para liberar el puerto. **Guardar informe** guarda el registro en un TXT local UTF-8. El programa no envía información por red.

## Informe automático sin hardware

Desde una carpeta con permiso de escritura, ejecuta en PowerShell `Start-Process .\JS-UltraRig-Virtual.exe -ArgumentList "--validate informe-01" -Wait -PassThru`. Usa una carpeta de destino nueva. Se generan report.json y report.txt con versión, huella del ejecutable, estado de las pruebas y detalle. Opcionalmente añade dentro de las comillas las rutas de la imagen y del paquete de referencia, en ese orden y sin espacios. El código 0 indica que se ejecutaron los diagnósticos, 1 indica error de prueba y 2 indica argumentos o escritura fallidos. Un bloqueo observado del firmware es un diagnóstico ejecutado. El campo ultrarig_verified permanece en false.

## Reproducir la compilación

Se utilizó Rust estable, Python 3, el destino x86_64-pc-windows-gnu y MinGW-w64. Configura un compilador C y enlazador para ese destino. Desde la raíz del proyecto ejecuta lo siguiente.

```sh
python prepare.py
rustup target add x86_64-pc-windows-gnu
cargo build --locked --release --target x86_64-pc-windows-gnu
python package.py
```

El ZIP queda en target. El script de preparación descarga exclusivamente las dependencias del emulador desde [fm1-emu en la revisión fijada](https://github.com/joakimeriksson/fm1-emu/tree/80943d68cb508865701e057a755be468e51d8837), comprueba cada archivo contra vendor/SHA256SUMS y rechaza conflictos locales. Requiere Git para aplicar tank.patch a las fuentes MIT del emulador y comprueba el resultado con vendor/TANK-SHA256SUMS. Cargo usa Cargo.lock. El empaquetador incluye los avisos de licencias y SHA256SUMS.txt. Para verificar el ejecutable en PowerShell usa `Get-FileHash .\JS-UltraRig-Virtual.exe -Algorithm SHA256` y compara con ese archivo.

### Validación automatizada

En Linux x64 se verificaron las pruebas del emulador y del proyecto. Las cuatro pruebas con archivos externos están marcadas como opcionales para que el proyecto se pueda compilar y probar sin distribuir firmware. Cuando se incluyen, comprueban los resultados observados, incluido el fallo reproducible de UltraRig. Las pruebas por sí solas no certifican el procesamiento de audio.

```sh
cargo test --locked --workspace --release
export FM1_V15=/ruta/FM-1_015.fwsc
export TANK_V99=/ruta/TANK-Gv2.fwsc
export UR141=/ruta/a141pub_g_app.bin
cargo test --locked --workspace --release -- --include-ignored
cargo run --locked --release -- "$FM1_V15"
cargo run --locked --release -- "$TANK_V99"
cargo run --locked --release -- "$UR141" "$TANK_V99"
```

El ejecutable se compiló de forma cruzada y se revisaron las dependencias PE. Quedan sin probar en Windows la ventana, el JIT, los puertos MIDI y el controlador físico ASIO. No se utilizó el Mac ni se realizaron pruebas físicas.

## Licencias y consulta al autor

[UltraRig](https://github.com/manuaguirre9/ultrarig) conserva su [licencia](https://github.com/manuaguirre9/ultrarig/blob/main/LICENSE.md) y sus avisos. El autor describe PolyForm Strict 1.0.0 y excepciones específicas. El uso personal no implica permiso general para modificar el firmware o el editor. El proyecto no incluye esos archivos, código del editor, capturas de amplificadores ni instaladores. El núcleo fm1-emu es de Joakim Eriksson y conserva la licencia MIT en vendor/LICENSE. Las dependencias de terceros conservan sus licencias.

Consulta sugerida para el [autor](https://ultrarig.app/contact?lang=es), pendiente de envío.

> Hola, estoy evaluando en privado la ejecución de UltraRig Alpha 14.1 para Tank-G V2 en un Acer con Windows y ASIO, sin pedalera. El paquete V099 de fábrica inicia ambos núcleos en fm1-emu. Con la partición de Alpha 14.1 sin cambios y el estado de referencia de V099 se detiene en la cuarta instrucción aparente, antes de inicializar audio. ¿Existe una interfaz de simulación autorizada o una compilación para emulador que pueda utilizar con tu permiso? Me servirían el punto de entrada, el estado inicial, los requisitos del códec y la forma admitida de conectar el editor. No necesito el código fuente ni redistribuir el firmware. Gracias.
