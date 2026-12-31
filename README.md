# JS UltraRig

**UltraRig en el ordenador, sin pedalera, o con la tuya de interfaz y botonera.** Una app portable para Windows y Mac que hace de Tank-G V2 virtual, y un plugin para usarlo dentro de un DAW. La primera vez se le instala el UltraRig oficial, como a una pedalera. Desde entonces se abre directamente en su editor, con la guitarra entrando y saliendo por una tarjeta de sonido.

**[Descargar la app para Windows o para Mac](https://github.com/jeremiascharts/JSUltrarig/releases/latest)**

Proyecto personal, independiente y sin ánimo de lucro. **No incluye nada de UltraRig**: cada uno lo descarga de su autor desde la app, o lo instala desde los paquetes oficiales.

**No es oficial**: no lo hacen ni lo respaldan Manuel Aguirre, autor de UltraRig, ni M-VAVE. UltraRig es gratis; si lo usas, [invítale un café a su autor](https://ultrarig.app/coffee).

## Estado

| | Estado |
|---|---|
| UltraRig alpha 15 y 14.1, sin modificar | Funcionan: bloques, capturas NAM A2, cajas (IR), presets, escenas y MIDI |
| Editor oficial | Funciona: el archivo de su autor, sin cambios, con un adaptador encima (ver «Cómo funciona») |
| Actualizar UltraRig | La app avisa de cada versión, la descarga, la prueba y pasa los bancos. Se puede volver a la anterior |
| Varias pedaleras a la vez, y bancos sin límite | Funcionan |
| Todos los presets en una lista, con buscador | Funciona ([Todos los presets](#todos-los-presets)) |
| Ranuras NAM propias: varias capturas `.nam` en cada preset | Probadas con capturas de ejemplo. Falta oírlas con las tuyas, y medir cuántas caben en el Acer ([Ranuras NAM](#ranuras-nam)) |
| Sonido en directo por ASIO | En uso en un Acer con procesador Intel y Windows 11. Con la 1.0.0, las cadenas más cargadas se cortaban allí de vez en cuando. La 1.1.0 calcula lo mismo con menos trabajo ([Velocidad](#velocidad)), y falta oírla en él |
| Sonido en directo en el Mac | Probado con tarjetas virtuales: lo que sale vuelve con el retardo que la app declara. Falta oírlo con una de verdad |
| Dentro de un DAW | Plugin VST3 para Windows y Mac, y Audio Unit para Mac ([Dentro de un DAW](#dentro-de-un-daw)). Probado con REAPER en los dos sistemas, y con los validadores pluginval y auval |
| Una pedalera de verdad como interfaz y botonera | Funciona con pedaleras simuladas: con el UltraRig de verdad dentro, y con lo que se sabe del programa de fábrica ([Con tu pedalera](#con-tu-pedalera)). Falta probarlo con una real |
| Otro multiefectos como interfaz | Se le calla por MIDI si se le escribe qué mandar, y se avisa de que pueden oírse los dos sonidos. Falta probarlo con uno real ([Con otro multiefectos](#con-otro-multiefectos)) |
| La ventana | En Windows, probada en uno simulado y en uso en ese Acer. En el Mac, probada con macOS 26 y 15, en procesadores de Apple e Intel |
| Perillas, pantalla, luces, Bluetooth y batería de la pedalera | No existen aquí. Se usa el editor |

**Lo que falta por confirmar.** No se ha comparado con una Tank-G de verdad. En el Acer no se han medido el cálculo, los cortes ni el retardo. La app está hecha para macOS desde el 10.13, pero no se ha probado en ninguno anterior al 15. El plugin está en uso en Live 12, en un Mac, y no se ha abierto en Cubase, Logic ni GarageBand. Ninguna pedalera de verdad ha hecho de interfaz todavía: que se callen y vuelvan a quedar como estaban está probado con pedaleras simuladas.

## Usarla

La app está en la [página de descargas](https://github.com/jeremiascharts/JSUltrarig/releases/latest): un ZIP para Windows y un DMG para Mac. También se puede hacer desde el código, como dice [Compilar y probar](#compilar-y-probar). En Windows no se instala; en el Mac se arrastra a Aplicaciones.

- **Windows** 10 u 11 de 64 bits, y una tarjeta de sonido con su controlador ASIO. Se extrae el ZIP entero y se abre `JS UltraRig.exe`. [LEEME.txt](LEEME.txt) explica los primeros pasos y qué hacer si algo no va bien. El programa no lleva firma digital: si Windows 11 tiene activado el Control inteligente de aplicaciones, no lo deja abrir.
- **Mac** con macOS 10.13 o posterior, con procesador Intel o de Apple. Vale cualquier tarjeta que macOS reconozca, con entradas y salidas. Se abre el DMG y se arrastra «JS UltraRig» a «Aplicaciones»; con la app van el plugin y las licencias. No lleva la firma de pago de Apple, así que la primera vez hay que permitirla en los Ajustes del Sistema: [LEEME-MAC.txt](LEEME-MAC.txt) dice cómo. El editor de UltraRig necesita un navegador más nuevo que el que traen los sistemas antiguos (en general, macOS 12 y anteriores), y ahí la app lo abre en Chrome.

En la barra de arriba está lo que no tiene la pedalera: una pestaña por pedalera, con sus bancos, cómo se conectan, la entrada, la salida, el retardo total, «Presets» y «NAM». Todo lo demás es el editor de UltraRig.

La app guarda lo suyo en la carpeta `datos`: en Windows, a su lado; en el Mac, en `~/Library/Application Support/JS UltraRig`, o a su lado si ya hay una. La misma carpeta sirve en los dos. Sólo usa internet para buscar y descargar UltraRig, desde el GitHub de su autor, y comprueba el SHA-256 que GitHub publica de cada archivo.

### Dentro de un DAW

La app trae el plugin, y lo instala el botón «Instalar el plugin» de sus Ajustes: VST3 en Windows, y VST3 y Audio Unit en el Mac. Sale entre los efectos como «JS UltraRig», con la misma ventana que la app y los editores de UltraRig dentro.

- **Usa el UltraRig de la app,** así que ella tiene que estar en ese ordenador, con UltraRig instalado.
- **Los presets, las pedaleras y sus bancos se guardan con el proyecto.** La primera vez son los de la app, y desde ahí ninguno toca los del otro. Lo que esté sin guardar en el editor no va con el proyecto. Si los bancos y las capturas del proyecto pasan de 64 MB, avisa de que no se han podido guardar.
- **Un banco pasa de un lado al otro cuando se pide,** con sus capturas, en su menú (otro clic en la pedalera): «Traer un banco de la app» y «Guardar este banco en la app». Siempre llega como un banco más, sin escribir encima de otro. Las ranuras de la pedalera que lo abre hacen en él lo que hacían allí (las que sobran quedan apagadas en ese banco); en la app, eso ocurre la primera vez que se abre.
- **El retardo se lo dice al DAW,** que lo descuenta. Es sólo el de UltraRig: a 48 kHz, 192 muestras (4 ms) con una pedalera, sea cual sea el búfer, y en serie cada una suma las suyas. Eso es con la alpha 15: con otra versión son las de esa versión y 64 más (1,3 ms) por pedalera en serie (en paralelo, 64 en total), porque sólo con la alpha 15 está comprobado que el sonido se puede sacar antes sin cambiar ni una muestra. Es lo que tarda un preset con captura; UltraRig tarda 64 menos (1,3 ms) sin ella, y 64 más en los primeros 17 segundos. A otra frecuencia, el plugin la convierte, y eso añade hasta 2 ms.
- **Cada plugin es una pedalera entera** y ocupa un núcleo del procesador.
- **Desde el DAW se automatizan** el preset, la escena y las ocho primeras capturas NAM (en el orden en que se ven, de la primera pedalera a la última), y con su mapeo MIDI se asignan a un controlador. «Sin cambio» deja la pedalera como está; con varias, el preset y la escena van a todas. Lo que el DAW active o apague de una captura se guarda en su proyecto, no en la captura, y deja de mandar al tocar su interruptor. Lo que se cambia en la ventana del plugin se ve en los parámetros (el preset y la escena, sólo si no están en «Sin cambio»), pero no se graba como automatización. Al cambiar de preset hay un silencio muy corto y se pierde lo que no esté guardado: conviene poner el cambio un poco antes.
- El MIDI de la pista no llega al plugin. No hay versión AAX (Pro Tools): Avid exige su propia firma.

### Con tu pedalera

Una Tank-G o una Cube Baby se puede elegir como tarjeta de sonido, conectada por USB. La guitarra entra por ella, el sonido lo hace el ordenador y vuelve a salir por ella. Así, una que no tiene la alpha 15 la toca.

**Mientras está con JS UltraRig, su propio sonido queda en pausa,** lleve el programa de fábrica o cualquier versión de UltraRig: no suenan dos presets a la vez. En la app, desde que se elige como tarjeta. En un DAW, mientras haya un plugin abierto, aunque la tarjeta del DAW sea otra.

| | Su sonido | Por debajo se oye | Sus botones |
|---|---|---|---|
| Tank-G con UltraRig 15 | Callado entero: en el afinador sólo deja salir lo que le manda el ordenador | Nada | Son los de la app |
| Cube Baby con UltraRig | Los bloques, apagados | La guitarra limpia. En la app, 18 dB más baja si su versión deja cambiar la ganancia | Son los de la app, si su UltraRig es de finales de diciembre de 2026 o posterior. Con uno anterior siguen siendo los suyos, y el preset que ponen suena hasta que se calla otra vez: de medio segundo a dos |
| Cube Baby de fábrica | Sus tres efectos, apagados | La guitarra limpia | Siguen siendo los suyos |
| Tank-G de fábrica | Sin efectos (bypass) | La guitarra limpia | Siguen siendo los suyos. El preset que ponen suena hasta que se calla otra vez: de medio segundo a dos |

- **Vuelve a quedar como estaba** al elegir otra tarjeta, al cerrar la app o al quitar el plugin. Conviene hacerlo antes de desconectarla. Lo que hay que decirle para eso se apunta en el disco antes de cambiarle nada. Así, si algo lo corta, se hace la próxima vez que la vea. Sus presets no se tocan.
- **Para editar los presets de la pedalera con su editor,** cierra antes la app y el DAW. Mientras la tienen, sus bloques están apagados, y así se guardarían.
- **Los botones que son de la app** pisan el mismo botón de la pedalera emulada, y lo que hacen se programa en el editor de la app.
- **Para que la guitarra limpia se note menos,** se puede probar a bajar el volumen de la pedalera y a subir «Entrada» lo mismo.
- **La Tank-G con UltraRig 15** tiene en el USB un canal con la guitarra tal como entra, que es el que usa la app. Se lleva ella sola 18 ms.
- **Si devuelve por el USB lo que el ordenador toca, se acoplaría.** La app se lo apaga a las que se dejan. Antes de tocar lo comprueba con medio segundo de ruido suave, y si aun así vuelve, no suena por ella y dice qué hay que apagar en su editor.
- **La tiene una sola ventana a la vez,** la app o uno de los plugins. Cuando esa se cierra, la coge otro plugin que esté abierto.
- La Tank-G de fábrica sólo trabaja a 44,1 kHz, y la app para Mac no puede usarla de tarjeta. En un DAW sí se puede.
- En Windows, la app la tiene para ella sola mientras tanto. No hace falta controlador.
- **Si no queda callada,** porque no puede o porque no lo confirma, la app y el plugin avisan de que se van a oír los dos sonidos.

### Con otro multiefectos

Un multiefectos de otra marca que haga de tarjeta de sonido por USB también vale: en los Ajustes se marca su tarjeta como «Es mi multiefectos». **No se ha probado ninguno de verdad.**

- **La app no sabe callarlo sola.** Avisa, en ella y en el plugin, de que se pueden oír su sonido y el de la app, y de qué hacer en él: apagar su monitor directo o poner un preset sin volumen, y elegir su entrada sin efectos (DI o «Dry»), que se recuerda para él.
- **Por MIDI, si se quiere:** un programa y un CC al usarlo y al soltarlo, con los números de su manual. MIDI no contesta, así que el aviso sigue. No se guarda nada en el multiefectos.
- **En el Mac se comprueba** si devuelve por el USB lo que el ordenador toca. En Windows, con ASIO, y en un DAW, no.
- **El plugin** toma los que estén marcados en la app y conectados, por su tarjeta o por su MIDI. La app y los plugins no se coordinan: cuando uno lo suelta, se le manda «Al soltarlo» aunque otro siga.

## Más allá de la pedalera

**El procesador de la Tank-G no es un límite aquí.** Con diez bloques pesados en la cadena, el firmware dice que usa el 14 % del suyo. El límite lo pone el ordenador, y los Ajustes de la app dicen cuánto se usa.

Los topes de memoria y de bloques son constantes del firmware de UltraRig, y su licencia no permite modificarlo. La app no los toca: enciende más pedaleras y guarda más memorias.

| | Una Tank-G V2 | Aquí |
|---|---|---|
| Presets guardados | 32 | 32 por banco, los bancos que se quieran, y todos en [una lista](#todos-los-presets) |
| Capturas guardadas | 15 | 15 por banco |
| Cajas guardadas | 8 | 8 por banco |
| Bloques a la vez | 16 | 16 por pedalera |
| Capturas a la vez | 1 | 1 por pedalera, y las que aguante el procesador en las [ranuras NAM](#ranuras-nam) |

Caben tantas pedaleras como hilos tenga el procesador, menos una. Cada una necesita entre 120 y 170 MB de memoria y uno de los núcleos. En serie, la salida de una entra en la siguiente, en mono: la entrada de guitarra de la Tank-G lo es. En paralelo, la guitarra entra en todas y sus salidas se suman, cada una con su nivel, su posición y su retraso.

La cadena de UltraRig tiene dos mitades de hasta 10 bloques, y 16 como mucho entre las dos. La primera es mono. Su editor los pone todos en la segunda y a los 10 dice que está llena. Entonces la app le pide que pase a la primera los que van antes del ampli, y luego los siguientes de uno en uno, hasta el primer efecto que esté en estéreo (siempre lo están rotary, ping-pong, dual delay y las reverbs menos plate, spring y drip; coro, vibrato y delay vienen así, pero pasan si les pones «Mono»; trémolo y doubler vienen en mono), o la división que lo lleve o que sea en estéreo: hasta ahí suenan igual, muestra a muestra. Si por uno de esos quedan 15, el aviso dice que el 16 aún entra por el «+» del principio. Cuando ya no cabe ninguno, ofrece seguir en otra pedalera: la nueva recibe la salida de la anterior, en mono, no reserva procesador para un ampli que no tiene, y añade unos 5 ms. En la primera mitad un efecto suena en mono, aunque después le pongas el estéreo, y las divisiones no tienen «L / R» ni «Abierta».

### Todos los presets

El botón «Presets» de la barra los junta por su nombre, banco a banco, con un buscador. Un clic y suena, en la pedalera que se está viendo o en la que ya tenga ese banco: si es del banco que tiene, al momento; si es de otro, mientras se enciende sigue sonando el de antes. Si hay algo sin guardar en el editor, pregunta antes. «+ 32 presets más» hace un banco nuevo. Para saber cómo se llaman, la app enciende por dentro una pedalera con cada banco y le pregunta, una vez mientras el archivo sea el mismo.

### Ranuras NAM

El botón «NAM» de la barra abre las capturas `.nam` del preset que está sonando. La guitarra pasa por ellas, de arriba abajo, antes de entrar en la pedalera, así que en la práctica son más bloques de la misma cadena, sin otra pedalera y sin más retardo. Valen las A1 y las A2 a 48 kHz, también las que UltraRig no acepta en su bloque. No hay un número máximo: lo pone el procesador. Una captura A2 gasta alrededor del 2,5 % de un núcleo de un Apple M3 (medido con una de ejemplo), y corre en el núcleo de su pedalera; con más pedaleras se reparten entre núcleos.

De cada ranura se elige qué captura es (una de las que ya has cargado, con «‹» y «›» para probarlas una tras otra, u «Otro archivo…»), si suena, la entrada, la salida y el orden. Si se cargan varios archivos a la vez no se encadenan: el primero ocupa una ranura si no había ninguna, y los demás quedan en la lista. Si la captura dice cuánto suena, sale igual de fuerte que en el plugin oficial de NAM en su modo normalizado. «Puerta de ruido» calla las capturas cuando no se toca: escucha lo que entra en ellas y sólo actúa con alguna activa. Quedan en `datos/nam`, y en un DAW, dentro del proyecto. Las toca [nam-rs](https://github.com/OpenSauce/nam-rs); son código de esta app, no de UltraRig, que no se modifica.

Cada preset y escena recuerda qué ranuras suenan, qué captura hay en cada una, su entrada, su salida y la puerta; las ranuras y su orden son de la pedalera. Una captura nueva suena donde se añade: en ese preset (desde la escena 2, sólo en esa escena); sin preset, en todos. Lo que se cambia en la escena 1 (o en un preset sin escenas) vale para todo el preset, menos las escenas con algo propio. Las capturas de todos los presets quedan cargadas, así que al cambiar de preset no se lee nada del disco. Al desmarcar «Cambiar con el preset y la escena», cada ranura queda como se puso para todos (las que sólo se pusieron en un preset y están sonando siguen sonando), y lo de cada preset se guarda para cuando se vuelva a marcar. Hasta la 1.8 la captura de cada ranura era la misma en todos: con las de entonces, suenan como sonaban. Va con el banco al renombrarlo, copiarlo o tirarlo a la papelera, pero se recuerda por el número del preset: moverlo o copiarlo en el editor no se lo lleva. Para saber dónde está, la app lee lo que la consola de la pedalera le contesta al editor y, cuando el editor está oculto o cerrado, se lo pregunta ella (empieza unos segundos después).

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

- **Le sobra procesador.** El emulador no imita las esperas de la memoria del chip, así que el medidor del editor marca menos que en la pedalera. No dice nada del ordenador: eso está en los Ajustes de la app. Un preset hecho aquí puede ser demasiado pesado para una de verdad.
- **La salida es la de auriculares**, en estéreo si el preset lo es. Las salidas de línea de la pedalera son mono.
- **Los controles físicos están quietos**, con el volumen general al máximo. El volumen es el de la barra.

## Velocidad

Segundos de cálculo por segundo de audio, con una pedalera y la alpha 15. Con más de 1 no da tiempo:

| Cadena | PC con Windows, 1.0.0 | PC con Windows, 1.1.0 | Mac M3, 1.1.0 |
|---|---|---|---|
| Preset vacío | 0,22 | 0,09 | 0,03 |
| Boost, captura, caja, coro, retardo y reverb | 0,48 | 0,32 | 0,13 |
| Pitch, captura, EQ, retardo y reverb | 0,51 | 0,35 | 0,14 |

El PC es de los que presta GitHub para probar código, con un Xeon a 2,8 GHz. En los cuatro que han tocado, la 1.1.0 es entre 1,4 y 1,7 veces más rápida que la 1.0.0 con una cadena cargada, y suena igual muestra a muestra. En el Acer no se ha medido: por lo que tardaba allí la 0.5.0, las cadenas más cargadas pasarían de 0,85 a 0,5.

Lo que ha cambiado en el motor:

- **Las esperas contadas se saltan.** El núcleo 1 de la pedalera pasa el rato contando vueltas hasta que le llega trabajo. El emulador ve cuántas serán iguales y las da por hechas.
- **El código que se usa va junto.** El compilador pone aparte lo que casi nunca se ejecuta (llamadas, salidas, errores), así que la caché del procesador se llena de lo que suena.

## Cómo funciona

- **El chip** de la pedalera (JieLi AC791N, dos núcleos pi32v2) lo hace [fm1-emu](https://github.com/joakimeriksson/fm1-emu), con los cambios de `vendor/tank.patch`. Un compilador al vuelo traduce su código a x86-64 o ARM64. El intérprete es la referencia: el sonido es idéntico, muestra a muestra.
- **UltraRig** se lee de sus paquetes oficiales (`src/packages.rs`), que se guardan como vienen. La imagen se decodifica en memoria, como lo hace el controlador de flash del chip (`src/image.rs`), y se comprueba con sus propios CRC. No se modifica ni se guarda decodificada.
- **Una versión nueva** se prueba entera antes de tocar nada (`src/app/install.rs`): arranca, contesta, encuentra los presets del banco más lleno y suena. Si no, no se instala. Cada versión tiene sus propios bancos, así que volver a la anterior los encuentra como estaban.
- **Las pedaleras** suenan juntas en `src/rack.rs`, cada una en su hilo. Un cambio de banco se prepara aparte, mientras la de ahora sigue sonando.
- **El audio** lo marca la tarjeta. Su aviso (`src/asio.rs`; `src/coreaudio.m` en el Mac, y `src/wasapi.c` con una pedalera en Windows) sólo copia muestras a dos colas sin bloqueos (`src/live.rs`). Un hilo con prioridad de audio ejecuta el firmware en bloques de 64 muestras. No hay deriva ni remuestreo.
- **El editor** es la página de los paquetes oficiales, servida desde el propio ordenador (`src/editor.rs`). Su archivo no se modifica, pero se carga con un adaptador encima (`src/ui/editor.html`): le pone un puerto serie USB que da al puerto emulado de la pedalera (`src/port.rs`); la primera vez la deja en español, sin su recorrido inicial y sin su aviso de versiones nuevas (de eso avisa la app); le pregunta si queda algo sin guardar; y cuando dice que la cadena está llena mueve el ampli, que ya no muestra, para llegar a los 16 bloques que admite el firmware.
- **Una pedalera de verdad** recibe las mismas órdenes que le da su editor (`src/app/real.rs`): por el puerto serie la Tank-G, y en mensajes MIDI largos la Cube Baby (`src/cable.c`, y `src/cable.m` en el Mac). Sus botones se ponen a enviar MIDI, y cada mensaje baja la patilla de ese botón en el chip emulado. A una con el programa de fábrica se le habla como su propio editor, y sólo se le escribe lo que olvida al apagarse o lo que después se le devuelve. Cómo estaba queda en un archivo por pedalera, en la carpeta de la app, y quien lo tiene cogido es quien tiene la pedalera.
- **El plugin** (`plugin/`) es una pieza pequeña: pasa el sonido y muestra la página. Las pedaleras las lleva un programa aparte, el mismo de la app sin su ventana (`--plugin`, en `src/app/daw.rs`), uno por cada plugin. Si se cae, el DAW sigue abierto. Cada bloque va y vuelve por una conexión local; el programa lo calcula antes de contestar y el plugin espera a que esté: por eso no añade retardo, y exporta más deprisa que en tiempo real sin perder nada.
- **La ventana** (`src/window.c`) es WebView2, la pieza de Microsoft que viene con Windows 11. Muestra la página de la app (`src/ui/`), y dentro de ella los editores. En el Mac (`src/window.m`) es WKWebView, la del propio sistema. Si no puede, la app se abre en el navegador.
- **Los bancos** se guardan mientras se toca, en un archivo nuevo que sustituye al anterior cuando está completo (`src/keep.rs`). Si no se puede (el disco está lleno, otro programa tiene cogido el archivo), se sigue intentando mientras la app esté abierta, aunque la pedalera ya tenga otro banco. Lo que se quita va a una papelera.
- **Los fallos ajenos** no la dejan sin abrir (`src/guard.rs`). Si el controlador de la tarjeta o WebView2 cierran el programa, la siguiente vez arranca sin ellos y lo dice.

## Consola

El mismo programa sirve sin ventana para procesar archivos o hablar con la pedalera. `FIRMWARE.json` es el del paquete oficial, con su `.bin` al lado:

```sh
# Procesar un WAV de 48 kHz con el preset 1A de un banco (de uno estéreo sólo entra el lado izquierdo)
js-ultrarig-virtual --rig FIRMWARE.json --state mi.banco --wav guitarra.wav salida.wav "AUDIO A2L" "PLOAD 0"

# Dar órdenes a la consola de UltraRig (INFO, STAT, PLIST…)
js-ultrarig-virtual --rig FIRMWARE.json --state mi.banco
```

En Windows el programa no tiene consola: el primer ejemplo procesa el WAV sin mostrar respuestas ni errores, y el segundo no sirve.

En macOS y Linux, `js-ultrarig-virtual CARPETA` no abre ventana ni tarjeta: escribe la dirección de la app, para mirarla en un navegador.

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

Para Mac, en un Mac, bastan las herramientas de línea de comandos de Apple:

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
python3 package.py mac
```

`package.py` deja en `target/` la carpeta de la app, con el plugin dentro, y su ZIP; en `target/mac/`, un DMG con la app, que lleva dentro el plugin y las licencias, y el enlace a Aplicaciones. No llevan nada de UltraRig.

```sh
cargo test --locked --workspace --release

# La app entera, usada como la usa su página. PAQUETES: una carpeta sólo con el .tar.gz y el .apk de la alpha 15
python3 tests/app.py target/release/js-ultrarig-virtual PAQUETES

# Además, con el firmware de verdad
ULTRARIG=/ruta/c15i_g_app.json cargo test --locked --release -- --ignored rig:: app::real app::daw
```

Pasan las 333 pruebas del motor (335 en x86-64), las 116 de la app, las 5 del plugin, las 14 de la app entera y las 10 con el firmware de verdad (alpha 15). [RESULTADOS.txt](RESULTADOS.txt) guarda el registro.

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

- **El código de este proyecto**, incluidos los cambios al emulador de `vendor/tank.patch`, tiene la licencia [PolyForm Strict 1.0.0](LICENSE.md): se puede usar sin fines comerciales, pero no cambiar ni repartir. Para otra cosa, hay que pedir permiso.
- **UltraRig**, su firmware y su editor, es de Manuel Aguirre, con licencia [PolyForm Strict 1.0.0](https://github.com/manuaguirre9/ultrarig/blob/main/LICENSE.md) y [avisos propios](https://github.com/manuaguirre9/ultrarig/blob/main/NOTICE.md). Permite el uso personal no comercial. No permite modificarlo ni hacer obras basadas en él, y sólo se pueden compartir gratis copias exactas de sus paquetes oficiales, junto con su `LICENSE.md` y su `NOTICE.md`. Este repositorio no contiene nada de UltraRig, y la app se comparte sin la carpeta `datos`.
- **fm1-emu** es de Joakim Eriksson, licencia MIT, en `vendor/LICENSE`.
- **nam-rs**, que toca las capturas de las ranuras NAM, licencia MIT. Cada paquete lleva la suya en `licencias` (en el Mac, dentro de la app).
- **WebView2** es de Microsoft: `vendor/webview2` lleva su cabecera, su biblioteca y su licencia.
- **El plugin VST3** declara las interfaces de Steinberg, que publica su SDK con licencia MIT, en `vendor/vst3`.
- UltraRig, M-VAVE, Tank-G, Cube Baby y los demás nombres son de sus dueños. ASIO is a registered trademark of Steinberg Media Technologies GmbH. VST is a registered trademark of Steinberg Media Technologies GmbH.

No subas los `.bin`, `.fwsc`, `.apk`, `.flash`, `.banco` ni los paquetes: `.gitignore` ya los excluye.
