# Especificación de continuación de JS UltraRig

Actualización del 28 de diciembre de 2026, con la 1.4.0 como referencia. El estado de cada función está en [README.md](README.md) y las medidas en [RESULTADOS.txt](RESULTADOS.txt). El destino es un Acer con procesador Intel, unos 8 GB, Windows 11 x64 y una M-Audio AIR 192 (variante por confirmar). La prioridad es la fidelidad al UltraRig auténtico; después, el equilibrio entre estabilidad y retardo.

## Dónde está el proyecto

| Objetivo | Estado |
|---|---|
| Reproducir el funcionamiento de la Tank-G con UltraRig en un ordenador | Hecho, con la alpha 15 y la 14.1 |
| Tocar en directo en el Acer | Hecho con la 1.0.0, que se corta de vez en cuando con cadenas cargadas. La 1.1.0 es entre 1,4 y 1,7 veces más rápida; falta oírla allí |
| Una app portable que se abre en el editor, y a la que se le instala y se le actualiza UltraRig | Hecho en la 1.0.0, en uso en el Acer |
| Ir más allá de la memoria de la Tank-G | Hecho hasta donde deja la licencia: varias pedaleras y bancos sin límite |
| Que el límite sea el procesador del ordenador | Hecho: el de la Tank-G no frena nada, y el motor aprovecha mejor el del PC |
| App para Mac, también para los antiguos | Hecho en la 1.2.0, para macOS 10.13 y posteriores. Probada en el 15 y en el 26; falta oírla con una tarjeta de verdad |
| Plugin para cualquier DAW | Hecho en la 1.3.0: VST3 en Windows y Mac, Audio Unit en Mac. AAX (Pro Tools) no: Avid exige su firma |
| Una pedalera de verdad como tarjeta de sonido y botonera | Hecho en la 1.4.0 y probado con pedaleras simuladas. Falta una de verdad |
| Cualquier otro multiefectos como interfaz, sin oírlo dos veces | Hecho hasta donde deja cada uno: MIDI escrito por quien lo usa, y un aviso. Falta uno de verdad |
| Compararlo con una pedalera real | Sin hacer. Haría falta grabar la misma señal por las dos |

## Evidencia que no debe perderse

### El chip y el firmware

- **La imagen va codificada en la flash.** El bloqueo antiguo en 0x02000126 se debía a ejecutarla tal cual. La entrada (0x02000120) sale del directorio de la propia imagen.
- **ALNK0:** canal 0 de salida, canal 1 de entrada, 64 cuadros por mitad, 48 kHz. Los bits 12 a 15 de CON0 indican la mitad de cada canal. Se deduce del código del firmware y del SDK público; falta confirmarlo en una pedalera.
- **El reloj virtual se queda en 360 MHz** y sobra procesador: antes se acaba la memoria. No hace falta imitar los 396 MHz del ajuste del autor.
- **El guardado silencia el sonido y no es del emulador.** El editor oficial guarda con `DO PSAVE…;SNAPSAVE 0…`, que calla 75 ms (120 si también escribe la escena).
- **Las dos versiones bajan el sonido a silencio durante 8 ms** entre 6,5 y 6,9 s después de empezar a sonar. No es un corte ni es nuestro.
- **Una pedalera con presets carga sola el último.** Lo que se mida para compararlo con otra cosa, en una vacía.
- **Cargar un preset calla la pedalera unos 53 ms,** y es cuando más trabajo hay. Lo que llega tarde en ese silencio no se oye: ni cuenta como corte ni sube el retardo.
- **En paralelo, una pedalera con captura y otra sin ella van separadas** 64 muestras en la alpha 15 y 128 en la 14.1. De ahí el «Retraso» de cada una. La alpha 15, además, acorta el suyo 64 muestras a los 17 s de sonar, en cuanto hay un silencio. La que no calla nunca se queda como estaba, y desde entonces va esas 64 por detrás de las otras.
- **El laboratorio de la 0.3.0** (un programa de prueba propio para pi32v2 y los ensayos con el firmware de fábrica V099) está en el historial: [`lab/`](https://github.com/jeremiascharts/JSUltrarig/tree/3bb282d08e107ce348a7179d905117b1e1e1a3ca/lab). Usa órdenes que la 1.0.0 ya no tiene.

### El motor

- **El intérprete es la referencia.** Cualquier mejora de velocidad tiene que dar el mismo sonido bit a bit, en ARM64 y en x86-64, y **con una captura cargada**: el peor fallo de la alpha 15 (ruido a todo volumen) sólo se oía en x86-64 y con captura.
- **Una prueba de sonido tiene que alimentar la pedalera como lo hace una sesión:** encendido natural, órdenes, `go_live` y bloques de 64 muestras. De otra forma, los dos núcleos se reparten el trabajo en otros momentos y la huella cambia sin que haya ningún fallo.
- **Un nivel correcto no demuestra que el audio lo sea.** Con uno de cada dos bloques en silencio, los picos y los contadores del firmware parecían normales. Hay que comparar la señal muestra a muestra.
- **Quien lee un indicador puede estar lejos de quien lo escribe.** El código compilado sólo guarda los indicadores (acarreo, cero…) que alguien lee después, y `flags_read_later` busca a ese lector hasta 32 instrucciones más allá: por los saltos, por las partes de un `if` que se saltan y en la vuelta siguiente de un `rep`. Con 8 bastaba para otros firmwares. UltraRig, al apagar o encender un bloque que está sonando, resta números de 64 bits en dos mitades separadas por hasta 14 instrucciones, y `reverb2`, `drip` y `halllite` sonaban distinto en cuanto ese código se compilaba. **Una prueba de sonido tiene que apagar y encender bloques, no sólo dejarlos puestos.**
- **Lo que más pesa es que el código compilado quepa en la caché del procesador.** Una cadena cargada son unos 6.000 trozos, y 10 MB de código. Poner aparte lo que casi nunca se ejecuta, sin cambiar una sola operación, ahorró entre un cuarto y un tercio del tiempo en un PC de verdad. **Rosetta no lo nota:** la velocidad en x86-64 se juzga en un PC.
- **Lo siguiente, si hiciera falta más:** el 55 % del tiempo está en ocho trozos, la multiplicación de la captura. Se puede hacer de cuatro en cuatro con SSSE3 y volver al código de ahora si un acumulador se acerca al límite. Con la captura de prueba nunca lo hace.
- **Un fallo dentro del hardware emulado no puede atravesar el código compilado.** Espera en `Ctx::panic` y sigue al salir de él. Así cae una pedalera y no el programa.

### La página del editor

- **Un puerto (un origen) por pedalera.** Dos páginas del mismo origen se quitan la pedalera una a otra. Los puertos no cambian de una vez a otra: lo que la página recuerda va con su dirección.
- **Nunca se le envía un `beforeunload` inventado:** cierra el puerto y deja un editor muerto. Se le pregunta por su nombre si hay algo sin guardar (`src/ui/editor.html`).
- **Se queda con el teclado al reconectar.** Que la ventana pierda el foco no es un clic en el editor.
- **Al dormir el equipo, el navegador corta sus conexiones y la pedalera sigue igual.** La página no puede enterarse: compara el reloj de la pedalera con el de verdad, la toma por reiniciada y olvida lo que falta por guardar. El puente sigue por donde iba (`src/port.rs`, `resume`), y la app pregunta antes de cerrar a cada página que llega hasta que una contesta.
- **Un cambio de banco que falla deja su editor suelto:** había soltado la pedalera antes de pedirlo. Se le dice como si la hubieran desenchufado un momento (`again`).
- **Fuera de la vista tiene que creer que lo está,** o sigue preguntando a la pedalera.
- **Su aviso de versión nueva se apaga:** actualiza pedaleras de verdad. Aquí actualiza la app.

### Las versiones de UltraRig

- **Su autor cambia archivos ya publicados.** La misma versión con otros archivos se ofrece como «corregida». Si con ellos no se leen sus bancos, no se instala: no habría versión anterior a la que volver.
- **El nombre de una versión descargada es el de su publicación,** no el que dice su página. Si no coincidieran, se ofrecería para siempre.
- **Los programas de otra versión se comparan por su nombre** antes que por su número M: un día puede numerarse de otra manera.
- **Del editor se guarda todo lo que lo acompaña,** no sólo lo que pide la página de hoy. Si una página futura no dice si queda algo sin guardar, se le pregunta a la persona.

### Windows

- **La 0.5.0 en el Acer** abrió la AIR 192, recibió y entregó audio, y calculaba unos 3,7 s por segundo en los primeros 0,8 s.
- **El controlador ASIO y WebView2 son código ajeno dentro del programa.** `src/guard.rs` apunta cada intento antes de hacerlo.
- **Un antivirus abre cada archivo recién escrito,** y mientras lo mira no deja darle su nombre, y alguno ni leerlo. Todo lo que se acaba de escribir se lee, se mueve y se borra insistiendo un momento (`src/keep.rs`, `insist`). Al guardar se insiste sólo con el nombre (`put`): escrito otra vez, lo volvería a abrir y no se guardaría nunca.
- **Un motor que va muy justo no recupera lo atrasado.** Con una carga de 1,01 esperaba 50 s en silencio hasta rendirse. Por eso a los 50 ms de silencio se vacían las colas y se sigue desde ahí.
- **Lo que vuelve tras un hueco es otro trozo del sonido.** Si empieza antes de que el anterior se haya apagado del todo, se oye un salto.
- **La tarjeta que se va y vuelve antes de 3 s avisa demasiado pronto:** la app aún no sabía que se había ido. Lo recuerda y vuelve a abrirla.
- **Con el panel del controlador abierto no se le puede pedir otra sesión.** Se espera a que lo cierren. Y al despertar el equipo se empieza otra: no todos los controladores siguen por su cuenta.

### El Mac

- **Hasta macOS 26, WebKit no le cuenta a la página que una respuesta ha empezado hasta que trae algún byte.** La consola de la pedalera calla hasta que le preguntan, y el editor no preguntaba porque seguía esperando la conexión. Por eso empieza con un trozo que no dice nada (`BLANK`, en `src/editor.rs`). En el macOS 26 donde se desarrolló no se notaba: **la app hay que probarla en otro sistema más viejo.**
- **La memoria del código compilado** es de sólo escribir o de sólo ejecutar para cada hilo en los procesadores de Apple (`MAP_JIT`). En los Intel, esas llamadas ni existen antes de macOS 11.
- **El `curl` de los Mac de hacia 2018 no conoce los certificados que GitHub usa hoy,** y el sistema sí. Las descargas van por él (`src/net.m`).
- **AppKit no hace caso a quien pide cerrar por segunda vez** mientras la página pregunta. La app lo recuerda y sale.
- **Sin permiso para el micrófono, macOS entrega silencio y no avisa.** Se pide antes de abrir la tarjeta.
- **Un programa que ya se ejecutó no se puede escribir encima:** el sistema recuerda la firma anterior y lo mata. Hay que escribir otro archivo y cambiarle el nombre.

### El plugin

- **Las pedaleras van en otro programa.** El compilador al vuelo, el firmware y sus hilos no viven dentro del DAW: un fallo suyo no se lleva el proyecto, y en el Mac un DAW firmado no deja crear código nuevo en su memoria.
- **Ese programa va dentro del propio plugin.** macOS abre las apps descargadas desde una carpeta que cambia cada vez, así que no vale apuntar a la app. Lo que sí se apunta es dónde está su carpeta `datos` (`carpeta.txt`).
- **La latencia declarada tiene que ser la real,** muestra a muestra. Se prueba con un clic por segundo y bloques de todos los tamaños. El firmware pone o quita 64 muestras él solo, según lleve o no una captura y el rato que lleve encendido. Eso no se declara: cambiar la latencia a mitad de un proyecto corta el sonido en muchos DAW.
- **La latencia es sólo la de las pedaleras, con cualquier búfer.** El programa calcula cada bloque antes de contestarlo (`Link::answer`), y cada pedalera da la mitad de su DMA que empieza a sonar en vez de la que acaba de hacerlo (`Rig::early`): el firmware la escribió entera mientras sonaba la otra, así que son las mismas muestras 64 antes, que cubren el bloque que el enlace tiene preparado y, en serie, el que cada pedalera espera a la anterior. Se compara muestra a muestra con el firmware real (`a_project_gets_what_the_pedal_gives_and_no_later`), y sólo se hace con las versiones que han pasado esa comparación (`rig::early`: hoy, la alpha 15). Las demás dan la mitad de siempre y declaran 64 más por pedalera en serie (en paralelo, 64 en total).
- **Un DAW puede estar encerrado por macOS en una carpeta suya,** a la que llama «carpeta personal». El programa del plugin busca la de la persona.
- **Lo que se automatiza son diez parámetros de número fijo** (preset, escena y NAM 1 a 8, `engine.h`). Al programa sólo va lo que el DAW cambia, con el bloque siguiente; restaurar un proyecto no manda nada. El preset y la escena llegan a las pedaleras por su consola, entre las líneas del editor (`Port::go`), y lo de las capturas va por encima de lo guardado sin escribirse. Sus valores van al final del estado del plugin, donde la 1.6.0 no mira. Al escribir a un archivo, no suena nada hasta que las pedaleras estén donde se pide.
- **La identidad del plugin no puede cambiar nunca:** los proyectos lo buscan por ella (`5EB1A7C4…` en VST3; `aufx jsur JSVR` en Audio Unit).
- **Algún DAW crea una segunda ventana sólo para preguntar su tamaño.** No puede vaciar la que está abierta.
- **Dos plugins del mismo proceso en el Mac comparten las clases de Objective-C.** Las del plugin llevan su versión en el nombre, para que una vieja no conteste por una nueva.

### Una pedalera de verdad como tarjeta

- **Elegirla como tarjeta es el modo.** No hay botón aparte: `take_pedal` la prepara antes de abrirla y `give_back` la deja como estaba al cerrarla, siempre en el hilo del sonido (`src/app/real.rs`). En un DAW la tarjeta es suya, así que el plugin busca cada segundo si hay una pedalera (`follow`) y la tiene mientras esté abierto. Ahí no le toca la ganancia, porque la guitarra puede entrar por otra tarjeta.
- **Se la reconoce por su fabricante** (`3654` o `301A`), no por el nombre. La Cube Baby se llama «USB2.0 Device» lleve lo que lleve, y su puerto MIDI, igual que su tarjeta.
- **Primero se apunta en el disco cómo dejarla, y después se le cambia algo** (`datos/pedalera ….txt`, una por tarjeta). Quien tiene ese archivo cogido es quien tiene la pedalera: la app o uno de los plugins. Un corte puede dejarla a medias, entera como interfaz o recién encendida: cada cosa se mira como esté entonces, y si ya dice lo que se le iba a decir, vale lo que estaba apuntado. No se le manda `GSAVE` ni `PSAVE` nunca.
- **La Tank-G** da la guitarra tal como entra por el segundo canal del USB (`USBA dry 1`), y con el afinador puesto (`TUNER 1 1`) sólo sale lo que le llega del ordenador. Sin eso, los dos canales llevan lo que suena, y ahí entra también lo que toca el ordenador, si no se le quita (`USBA loop 0`).
- **La Cube Baby** no conoce esas órdenes. Se le apagan los bloques uno a uno (`FXE`, y `AMP`), y como sus ajustes se guardan solos, devolverlos es imprescindible. No se sabe si su USB devuelve lo que toca el ordenador: por eso el ruido de prueba (`howls`, en `src/card.rs`).
- **Con el programa de fábrica** no hay consola. Se le habla como su propio editor: `is`, `read` y `write` (`packed`). Sólo se escribe donde olvida al apagarse, o donde después se le devuelve, y la lista de esos sitios está en el código: en los demás guarda sus presets y su programa. Entre dos escrituras, 50 ms, o se cuelga. A la Cube se le apagan los tres efectos en la copia que suena, y la Tank-G pasa a bypass.
- **Una con sus propios botones vuelve a sonar al pisarlos.** `hush` se lo pregunta dos veces por segundo y la calla otra vez, apuntando el preset nuevo. La Cube de fábrica no sabe decirlo. A una Cube con los botones puestos para la app sólo se le pregunta si sigue ahí: si suena, es que alguien la está editando.
- **La consola de la Cube Baby es su puerto MIDI.** Cada línea va en un mensaje largo, con los bytes repartidos de siete en siete bits y una suma al final. En Windows ese puerto es para un solo programa.
- **Los botones** envían un control cada uno (102 a 105), y bajan la patilla de ese botón en el chip emulado. Así, el firmware distingue por sí mismo un toque de una pulsación larga. Entre dos cambios pasan al menos 20 ms, o no los vería.
- **En el Mac, Core MIDI le cuenta los aparatos nuevos al hilo que lo usó primero, y sólo si escucha.** En la app es el de la ventana, y por eso el cable espera a `window_listens`. En el plugin es el de `follow`, que descansa escuchando (`rest`).

### Otro multiefectos como interfaz

- **Sólo se da por callada una pedalera que lo dice:** la Tank-G con UltraRig, cuando contesta que está en el afinador (`Is.silent`). Con todo lo demás, y con un multiefectos ajeno siempre, se avisa de que se oyen los dos sonidos (`units::twice`). Lo que no se sabe cuenta como que suena.
- **Lo que se le dice lo escribe quien lo usa** (`src/app/units.rs`, `settings::Unit`, por el nombre de su tarjeta): un programa y un CC al usarlo y al soltarlo. No hay archivo de notas ni se recupera tras un corte, como sí con una pedalera: un cambio de programa no guarda nada en él.
- **Atajos a sabiendas:** sin selección de banco; en Windows con ASIO no se comprueba el eco; la app y los plugins no se reparten un multiefectos, y el primero que lo suelta lo deja para todos.
- **En el Mac**, un aparato MIDI conectado después lo ven el hilo de `follow` y, al cerrar, el principal del plugin, porque `follow` es el primero que usa Core MIDI y escucha. Comprobado con un destino virtual y `src/cable.m`.
- **No se ha probado ningún multiefectos de verdad.**

## Estructura

```mermaid
flowchart TD
  T["Tarjeta: ASIO, Core Audio o una pedalera; o el plugin en un DAW"] <--> Q["Dos colas sin bloqueos"]
  Q <--> R["Las pedaleras, en serie o en paralelo"]
  R --- P["Cada una: UltraRig sin modificar en su chip emulado"]
  P --- B["Su banco"]
  V["Ventana: la página de la app"] --- E["Un editor oficial por pedalera"]
  E <--> S["Puerto serie emulado"]
  M["Controlador MIDI"] --> S
  D["Botones de una pedalera de verdad"] --> P
  S <--> P
  G["GitHub del autor, o un archivo"] --> I["Instalar y actualizar"]
  I --> P
```

| Archivo | Qué hace |
|---|---|
| `src/app.rs`, `src/app/pedals.rs`, `src/app/install.rs` | La app sin su ventana: qué hay encendido, los bancos, instalar y cambiar de versión |
| `src/site.rs`, `src/ui/app.*`, `src/http.rs` | La página de la app y el servidor local, sólo para este ordenador |
| `src/window.c`, `src/window.m`, `src/page.m`, `src/window.rs` | La ventana: la de Windows, la del Mac y lo que comparten |
| `plugin/src/lib.rs`, `plugin/src/rate.rs` | El plugin por dentro: el programa que lanza, los bloques que van y vuelven, la frecuencia |
| `plugin/src/vst3.*`, `plugin/src/au.m`, `plugin/src/view.*` | Lo que ve el DAW: VST3, Audio Unit y la ventana en cada sistema |
| `src/app/daw.rs`, `src/app/plugin.rs` | La app dentro de un DAW, con lo que guarda el proyecto; e instalar el plugin |
| `src/editor.rs`, `src/ui/editor.html`, `src/port.rs` | El editor oficial y el puerto serie que cree tener |
| `src/packages.rs`, `src/releases.rs`, `src/net.rs`, `src/net.m` | Los paquetes oficiales: leerlos, saber cuáles hay, bajarlos |
| `src/firmware.rs`, `src/image.rs`, `src/rig.rs` | El firmware, su imagen y la pedalera que lo ejecuta |
| `src/rack.rs`, `src/live.rs`, `src/sound.rs`, `src/meter.rs` | Las pedaleras juntas, las colas y el retardo, el hilo del sonido, los formatos |
| `src/asio.rs`; `src/card.rs`, con `src/coreaudio.m` y `src/wasapi.c` | La tarjeta: por su controlador ASIO, o por el sistema (el Mac, y una pedalera en Windows) |
| `src/app/real.rs`, `src/cable.c`, `src/cable.m` | Una pedalera de verdad: qué se le dice, y el cable en cada sistema |
| `src/app/units.rs` | Un multiefectos de otra marca: qué se le dice por MIDI, y el aviso de los dos sonidos |
| `src/store.rs`, `src/keep.rs`, `src/migrate.rs`, `src/settings.rs` | La carpeta `datos`: versiones, bancos, pasarlos de una versión a otra, ajustes |
| `src/guard.rs`, `src/system.rs` | Lo que podría cerrar el programa, y lo que se le pide al sistema |
| `vendor/tank.patch` | Los cambios en fm1-emu, incluido el compilador para x86-64 |

## Más allá de esto

La memoria, los bloques por preset, las capturas y el retardo interno son constantes de UltraRig. Su licencia (PolyForm Strict) no permite modificarlo ni hacer obras basadas en él. El único camino que queda es acordarlo con su autor. Copiar sus algoritmos leyendo el firmware no sirve: sería una obra basada en él.

## Reglas

- No redistribuir ni modificar el firmware, el editor ni los paquetes. La imagen decodificada no se escribe en disco.
- En el emulador sólo entran mejoras generales. Nada de listas, direcciones ni fragmentos sacados del código de UltraRig, tampoco en las pruebas.
- Convertir en prueba automática cada fallo demostrado. Pasar toda la batería, en los dos procesadores, al cerrar una versión.
- No inventar respuestas de hardware para que pase una prueba.
- Una sola entrega terminada, sin versiones de prueba para quien toca.

## Lo que falta medir

El plugin calcula cada bloque dentro del turno del DAW. Falta probarlo en Live, en el M3 y en el Acer, con 64, 128 y 256 muestras y una cadena pesada con captura: que no haya chasquidos ni aviso de sobrecarga, y que un clic grabado llegue donde dice el retardo declarado.

En el Acer, los Ajustes de la app muestran el cálculo, los cortes y el retardo, y `datos/registro.txt` guarda los de cada sesión. El retardo real de ida y vuelta se mide con un cable de la salida a la entrada.

Con una pedalera de verdad elegida como tarjeta, `datos/registro.txt` guarda lo que contestó, lo que se le dijo y, si no se pudo tocar por ella, cuánto devolvía y cuántas muestras después. Con la Cube Baby es lo primero que hay que saber: si devuelve lo que toca el ordenador, haría falta restárselo (cancelación de eco) para usarla así.

## Referencias públicas

- [UltraRig](https://github.com/manuaguirre9/ultrarig/releases), [avisos](https://github.com/manuaguirre9/ultrarig/blob/main/NOTICE.md), [licencia](https://github.com/manuaguirre9/ultrarig/blob/main/LICENSE.md) y [página del proyecto](https://ultrarig.app/es/).
- [fm1-emu](https://github.com/joakimeriksson/fm1-emu) y su [documentación del firmware de fábrica](https://github.com/joakimeriksson/fm1-emu/blob/master/docs/stock-firmware.md).
- [Audio de la FM-1](https://fm1-dev.github.io/wiki/Audio-Output.html), [cadena de arranque](https://fm1-dev.github.io/wiki/Boot-Chain-and-Bootloaders.html) y [controles](https://fm1-dev.github.io/wiki/Controls.html).
- [WebView2](https://learn.microsoft.com/microsoft-edge/webview2/) y [compatibilidad de M-Audio con Windows 11](https://support.m-audio.com/en/support/solutions/articles/69000810071-m-audio-windows-11-compatibility).
