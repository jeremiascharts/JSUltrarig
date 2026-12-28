# JS UltraRig

**UltraRig en el ordenador, sin pedalera.** Una app portable para Windows que hace de Tank-G V2 virtual. La primera vez se le instala el UltraRig oficial, como a una pedalera. Desde entonces se abre directamente en su editor, con la guitarra entrando y saliendo por una tarjeta de sonido ASIO.

**[Descargar la app para Windows](https://github.com/jeremiascharts/JSUltrarig/releases/latest)**

Proyecto personal, independiente y sin ánimo de lucro. **No incluye nada de UltraRig**: cada uno lo descarga de su autor desde la app, o lo instala desde los paquetes oficiales.

## Estado

| | Estado |
|---|---|
| UltraRig alpha 15 y 14.1, sin modificar | Funcionan: bloques, capturas NAM A2, cajas (IR), presets, escenas y MIDI |
| Editor oficial | Funciona, con la página de su autor sin cambios |
| Actualizar UltraRig | La app avisa de cada versión, la descarga, la prueba y pasa los bancos. Se puede volver a la anterior |
| Varias pedaleras a la vez, y bancos sin límite | Funcionan |
| Sonido en directo por ASIO | La 1.0.0 va bien en un Acer con procesador Intel y Windows 11, según quien lo usa |
| La ventana de la 1.0.0 | Probada en un Windows simulado, y en uso en ese Acer |
| Botones, perillas, pantalla, luces, Bluetooth y batería de la pedalera | No existen aquí. Se usa el editor |

**Lo que falta por confirmar.** No se ha comparado con una Tank-G de verdad. En el Acer no se han medido el cálculo, los cortes ni el retardo.

## Usarla

Hace falta Windows 10 u 11 de 64 bits y una tarjeta de sonido con su controlador ASIO. La app está en la [página de descargas](https://github.com/jeremiascharts/JSUltrarig/releases/latest), en un ZIP. También se puede hacer desde el código, como dice [Compilar y probar](#compilar-y-probar). No se instala: se extrae el ZIP entero y se abre `JS UltraRig.exe`. [LEEME.txt](LEEME.txt) explica los primeros pasos y qué hacer si algo no va bien. El programa no lleva firma digital: si Windows 11 tiene activado el Control inteligente de aplicaciones, no lo deja abrir.

En la barra de arriba está lo que no tiene la pedalera: una pestaña por pedalera, con sus bancos, cómo se conectan, la entrada, la salida y el retardo total. Todo lo demás es el editor de UltraRig.

La app guarda lo suyo en la carpeta `datos`, a su lado. Sólo usa internet para buscar y descargar UltraRig, desde el GitHub de su autor, y comprueba el SHA-256 que GitHub publica de cada archivo.

## Más allá de la memoria de la pedalera

Los topes de memoria son constantes del firmware de UltraRig, y su licencia no permite modificarlo. La app no los toca: enciende más pedaleras y guarda más memorias.

| | Una Tank-G V2 | Aquí |
|---|---|---|
| Presets guardados | 32 | 32 por banco, y los bancos que se quieran |
| Capturas guardadas | 15 | 15 por banco |
| Cajas guardadas | 8 | 8 por banco |
| Bloques a la vez | 16 | 16 por pedalera |
| Capturas a la vez | 1 | 1 por pedalera |

Caben hasta 8 pedaleras, y siempre una menos que hilos tenga el procesador. Cada una necesita entre 120 y 170 MB de memoria y uno de los núcleos. En serie, la salida de una entra en la siguiente. En paralelo, la guitarra entra en todas y sus salidas se suman, cada una con su nivel, su posición y su retraso.

## Retardo

A 48 kHz, con el búfer de 128 muestras con el que empieza la app:

| Parte | Muestras | ms |
|---|---|---|
| UltraRig alpha 15 sin captura | 192 | 4,0 |
| UltraRig alpha 15 con captura | 256 | 5,3 |
| Colas: búfer de 128 y reserva de 128 | 256 | 5,3 |
| Cada pedalera más en serie | 256 o 320 | 5,3 o 6,7 |
| Tarjeta de sonido | lo que declare su controlador | |

La alpha 14.1 tarda más: 320 muestras sin captura y 448 con ella. La alpha 15, a los 17 s de sonar y en cuanto hay un silencio, acorta el suyo 64 muestras (1,3 ms). Esa parte es del firmware sin modificar y no depende del ordenador.

Al cambiar de preset, el firmware calla unos 55 ms. La primera vez que suena un preset con bloques nuevos el motor los compila, y el silencio es mayor: de 200 a 240 ms en x86-64 emulado en el Mac.

El retardo de las colas no cambia mientras se toca. Un bloque que llega tarde suena como un silencio breve con bordes suaves y se descarta. La reserva crece entonces lo que faltó, y la app lo recuerda para la próxima vez. Con 50 ms de silencio se empieza otra vez desde ahí, sin esperar a que el motor recupere lo atrasado: en un ordenador justo tardaría segundos. Si llega tarde mientras las pedaleras están calladas, como al cargar un preset, no se oye y no cuenta.

## En qué se diferencia de una Tank-G

- **Le sobra procesador.** El emulador no imita las esperas de la memoria del chip, así que el medidor del editor marca menos que en la pedalera. Un preset hecho aquí puede ser demasiado pesado para una de verdad.
- **La salida es la de auriculares**, en estéreo si el preset lo es. Las salidas de línea de la pedalera son mono.
- **Los controles físicos están quietos**, con el volumen general al máximo. El volumen es el de la barra.

## Velocidad

Segundos de cálculo por segundo de audio, en un Apple M3:

| Cadena | ARM64 | x86-64 (Rosetta) |
|---|---|---|
| Alpha 15, preset vacío | 0,08 | 0,16 |
| Alpha 15, una captura | 0,14 | 0,25 |
| Alpha 15, captura, retardo y reverb | 0,16 | 0,29 |
| Alpha 15, el preset más pesado del banco de prueba | 0,18 | 0,32 |
| Alpha 14.1, una captura | 0,15 | 0,22 |

La 0.5.0 tardaba 0,62 y 1,4 con la captura de la 14.1, y en el Acer unos 3,7. Con esa misma proporción, un preset de la alpha 15 con captura tardaría allí entre 0,65 y 0,85. Es una estimación: en el Acer va bien, pero no se ha medido.

## Cómo funciona

- **El chip** de la pedalera (JieLi AC791N, dos núcleos pi32v2) lo hace [fm1-emu](https://github.com/joakimeriksson/fm1-emu), con los cambios de `vendor/tank.patch`. Un compilador al vuelo traduce su código a x86-64 o ARM64. El intérprete es la referencia: el sonido es idéntico, muestra a muestra.
- **UltraRig** se lee de sus paquetes oficiales (`src/packages.rs`), que se guardan como vienen. La imagen se decodifica en memoria, como lo hace el controlador de flash del chip (`src/image.rs`), y se comprueba con sus propios CRC. No se modifica ni se guarda decodificada.
- **Una versión nueva** se prueba entera antes de tocar nada (`src/app/install.rs`): arranca, contesta, encuentra los presets del banco más lleno y suena. Si no, no se instala. Cada versión tiene sus propios bancos, así que volver a la anterior los encuentra como estaban.
- **Las pedaleras** suenan juntas en `src/rack.rs`, cada una en su hilo. Un cambio de banco se prepara aparte, mientras la de ahora sigue sonando.
- **El audio** lo marca la tarjeta. Su aviso (`src/asio.rs`) sólo copia muestras a dos colas sin bloqueos (`src/live.rs`). Un hilo con prioridad de audio ejecuta el firmware en bloques de 64 muestras. No hay deriva ni remuestreo.
- **El editor** es la página de los paquetes oficiales, servida sin cambios desde el propio ordenador (`src/editor.rs`). Cree estar hablando con un puerto serie USB: al otro lado está el puerto USB emulado de la pedalera (`src/port.rs`).
- **La ventana** (`src/window.c`) es WebView2, la pieza de Microsoft que viene con Windows 11. Muestra la página de la app (`src/ui/`), y dentro de ella los editores. Si no puede, la app se abre en el navegador.
- **Los bancos** se guardan mientras se toca, en un archivo nuevo que sustituye al anterior cuando está completo (`src/keep.rs`). Si no se puede (el disco está lleno, otro programa tiene cogido el archivo), se sigue intentando mientras la app esté abierta, aunque la pedalera ya tenga otro banco. Lo que se quita va a una papelera.
- **Los fallos ajenos** no la dejan sin abrir (`src/guard.rs`). Si el controlador de la tarjeta o WebView2 cierran el programa, la siguiente vez arranca sin ellos y lo dice.

## Consola

El mismo programa sirve sin ventana para procesar archivos o hablar con la pedalera. `FIRMWARE.json` es el del paquete oficial, con su `.bin` al lado:

```sh
# Procesar un WAV de 48 kHz (mono o estéreo) con el preset 1A de un banco
js-ultrarig-virtual --rig FIRMWARE.json --state mi.banco --wav guitarra.wav salida.wav "AUDIO A2L" "PLOAD 0"

# Dar órdenes a la consola de UltraRig (INFO, STAT, PLIST…)
js-ultrarig-virtual --rig FIRMWARE.json --state mi.banco
```

En Windows el programa no tiene consola: el primer ejemplo procesa el WAV sin mostrar respuestas ni errores, y el segundo no sirve.

En macOS y Linux no hay ventana ni tarjeta: `js-ultrarig-virtual CARPETA` escribe la dirección de la app, para abrirla en Chrome o Edge.

## Compilar y probar

```sh
python3 prepare.py
cargo build --locked --release
```

`prepare.py` descarga el emulador desde [fm1-emu en la revisión fijada](https://github.com/joakimeriksson/fm1-emu/tree/80943d68cb508865701e057a755be468e51d8837), comprueba cada archivo con `vendor/SHA256SUMS`, aplica `vendor/tank.patch` y comprueba el resultado con `vendor/TANK-SHA256SUMS`. Si encuentra un archivo modificado, se detiene sin tocarlo.

Para Windows hacen falta el destino de Rust y [llvm-mingw](https://github.com/mstorsjo/llvm-mingw), con su carpeta `bin` en el `PATH`:

```sh
rustup target add x86_64-pc-windows-gnullvm
python3 package.py
```

`package.py` deja en `target/` la carpeta de la app y su ZIP. No llevan nada de UltraRig.

```sh
cargo test --locked --workspace --release

# La app entera, usada como la usa su página. PAQUETES: una carpeta sólo con el .tar.gz y el .apk de la alpha 15
python3 tests/app.py target/release/js-ultrarig-virtual PAQUETES

# Además, con el firmware de verdad
ULTRARIG=/ruta/c15i_g_app.json cargo test --locked --release -- --ignored rig::
```

Pasan las 332 pruebas del motor (334 en x86-64), las 89 de la app, las 12 de la app entera y las 10 con el firmware de verdad. [RESULTADOS.txt](RESULTADOS.txt) guarda el registro.

### Paquetes verificados

| Archivo | SHA-256 |
|---|---|
| `UltraRig-alpha15-v2-win.zip` | `36cbf3f9e6591b7f076f65b07adc291c7b0aac9df609efd8abecd4abec704e0b` |
| `UltraRig-alpha15-v2-linux-x64.tar.gz` | `71b2116c500ac227aee1c00d08eddf24465552a5607b4a884c2d4af415570ac5` |
| `UltraRig-alpha15-android.apk` | `1f2614ed5ebf702d2b2498c03bdf763a8d42a110087dfc5bf5e6aa241af65e8d` |
| `UltraRig-alpha14.1-android.apk` | `000cca2c3c51c44f71b998b8ac617f5ed4579e99a9f86e671344d029544ef3a9` |
| `a141pub_g_app.bin`, de la alpha 14.1 | `4ac3d8e719af9d454d3d7795b784972fb8cf9cf905d9ef09ba4089e5cc6f6ab9` |

## Qué hubo que arreglar

La versión 0.3.0 se detenía en 0x02000126 tras tres instrucciones. No faltaba ninguna en el emulador ni había fallos en UltraRig:

1. **La imagen se ejecutaba cifrada.** La flash guarda la aplicación codificada en bloques de 32 bytes y el controlador del chip la decodifica al leerla.
2. **Interrupciones perdidas entre núcleos.** El salto de los tiempos de espera del núcleo 0 pasaba por encima de los avisos del núcleo 1.
3. **Lectura en la dirección 0.** El análisis anticipado del emulador seguía una llamada que nunca se ejecuta y disparaba la protección de memoria.
4. **El USB virtual no conocía los puertos serie**, que es por donde hablan UltraRig y su editor.
5. **El audio sólo modelaba la salida del FM-1**: un canal a 44,1 kHz. La Tank-G usa un canal de salida y otro de entrada a 48 kHz.
6. **La mitad activa del búfer sólo se indicaba para el canal 3.** Cada canal tiene su bit. Sin él, uno de cada dos bloques salía en silencio.

Cada arreglo tiene su prueba.

## Licencias

- **El código de este proyecto**, incluidos los cambios al emulador de `vendor/tank.patch`, tiene la licencia [PolyForm Noncommercial 1.0.0](LICENSE.md): se puede usar, cambiar y compartir, pero no con fines comerciales.
- **UltraRig**, su firmware y su editor, es de Manuel Aguirre, con licencia [PolyForm Strict 1.0.0](https://github.com/manuaguirre9/ultrarig/blob/main/LICENSE.md) y [avisos propios](https://github.com/manuaguirre9/ultrarig/blob/main/NOTICE.md). Permite el uso personal no comercial. No permite modificarlo ni hacer obras basadas en él, y sólo se pueden compartir gratis copias exactas de sus paquetes oficiales, junto con su `LICENSE.md` y su `NOTICE.md`. Este repositorio no contiene nada de UltraRig, y la app se comparte sin la carpeta `datos`.
- **fm1-emu** es de Joakim Eriksson, licencia MIT, en `vendor/LICENSE`.
- **WebView2** es de Microsoft: `vendor/webview2` lleva su cabecera, su biblioteca y su licencia.

No subas los `.bin`, `.fwsc`, `.apk`, `.flash`, `.banco` ni los paquetes: `.gitignore` ya los excluye.
