# JS UltraRig Virtual · 0.1.0

**Diagnóstico portátil para Windows 11 x64. El firmware UltraRig Alpha 14.1 aún no arranca.** La aplicación no procesa el instrumento ni activa salidas. Es un proyecto independiente y privado para evaluar si se puede ejecutar el firmware auténtico de una Tank-G V2 sin pedalera en un Acer Intel con unos 8 GB de RAM y una M-Audio AIR 192.

## Prueba realizada con el archivo oficial

Usé la [publicación Alpha 14.1](https://github.com/manuaguirre9/ultrarig/releases/tag/alpha14.1) y elegí la variante Tank-G V2 para el primer ensayo. El manifiesto identifica el JieLi AC791N a 396 MHz y una flash de 1 MiB. El archivo de aplicación ocupa el intervalo de flash [0x4000, 0xA4000). El comienzo de ese intervalo no determina por sí solo dónde debe empezar a ejecutar la CPU.

| Comprobación | Resultado |
| --- | --- |
| Archivo | a141pub_g_app.bin, 655 360 bytes |
| SHA-256 del archivo | 4ac3d8e719af9d454d3d7795b784972fb8cf9cf905d9ef09ba4089e5cc6f6ab9 |
| SHA-256 del paquete de Linux analizado | 0443fa2cb591df2ed7c834d14eff08586ba71d0ea8ede7587a95a0b0e5ef28e0 |
| Lector de actualizaciones de FM-1 | Rechaza la partición porque espera un paquete .fwsc |
| Prueba de ejecución directa | Carga del primer byte en la base XIP del emulador sin cargador. Instrucción desconocida, PC 0x02000000, cero instrucciones completadas y cero entregas de audio |

El último ensayo comprueba una hipótesis concreta. Todavía se desconoce el estado de entrada que espera la aplicación. El resultado no permite atribuir la causa a una instrucción ausente, a la potencia del Acer ni a una incompatibilidad definitiva. Tampoco permite medir cuántos efectos soportaría.

## Qué falta para tocar

El Intel x64 necesita traducir la arquitectura pi32v2 y reproducir los periféricos del equipo. El emulador de FM-1 aporta CPU, memoria y periféricos de otro producto con el mismo chip. El SDK de un chip puede servir para compilar código fuente destinado a ese chip. El binario de actualización por sí solo no aporta ese código ni convierte el DSP en una aplicación de Windows.

Para comprobar el arranque auténtico necesitamos una vía documentada y autorizada por el autor, por ejemplo una compilación para simulación con punto de entrada, estado inicial, mapa de memoria y requisitos de la placa. Quedan por validar la entrada y salida de audio de la Tank-G, interrupciones, temporizadores, persistencia, controles y comunicación con el editor. La interfaz original depende de la comunicación con el equipo. Aún no hay integración con ella, efectos NAM, IR, presets, escenas ni control remoto.

El objetivo de rendimiento es sostener la cadena real sin cortes a 48 kHz y medir latencia física y carga en el Acer con la AIR 192. Un búfer de 128 muestras da 2,67 ms por entrega. Incluso con margen de CPU, los límites internos de una versión de firmware pueden seguir vigentes. Cualquier ampliación depende del diseño y de la autorización del autor.

## Uso opcional en el Acer al realizar las pruebas físicas

1. Extrae el ZIP completo. Abre JS-UltraRig-Virtual.exe desde la carpeta. Es una compilación sin firma digital. No requiere instalar Rust, Python ni una pedalera. El programa no ejecuta el instalador de UltraRig ni escribe en una pedalera.
2. El registro muestra el procesador y la memoria que detecta Windows. **Probar núcleo y DMA** comprueba una lectura de RAM y un salto en un bucle sintético, luego dos mitades de 64 cuadros del DMA de FM-1 con datos de prueba en memoria. Este ensayo no usa la interfaz ni mide efectos.
3. **Abrir firmware .bin** es opcional. Sólo acepta una copia local que coincida en tamaño y SHA-256 con el archivo de la tabla. Si no dispones del archivo puedes usar todas las demás funciones. Se espera el fallo de arranque descrito arriba.
4. Para **Medir**, usa el controlador ASIO de 64 bits del modelo exacto de AIR 192. El sufijo del modelo queda por confirmar. Conecta el instrumento a su entrada y elige el canal correspondiente. Configura 48 kHz desde el panel del fabricante. Empieza con el búfer preferido del controlador. Prueba 128 y 64 si los admite. Si la interfaz está ocupada, cierra las otras aplicaciones de audio. Si instalas un controlador nuevo, vuelve a abrir el programa.
5. Toca durante cinco segundos. Puedes pulsar **Parar**. La aplicación lee una entrada, calcula el pico y descarta las muestras. No graba audio. Si se escucha señal directa, revisa la monitorización de la interfaz. Un pico próximo a 0 dBFS indica poco margen. Cero entregas indica que el controlador no entregó datos. El informe muestra las latencias declaradas si están disponibles y cuenta intervalos mayores al doble del período. Esos intervalos sugieren irregularidad, sin demostrar pérdida de audio. La latencia real de ida y vuelta requiere una medición física independiente.
6. El monitor MIDI permite ver el último mensaje de canal, incluidos CC y cambios de programa. Selecciona **Desconectado** para liberar el puerto. **Guardar informe** guarda el registro en un TXT local UTF-8. El programa no envía información por red.

## Reproducir la compilación

Se utilizó Rust estable, Python 3, el destino x86_64-pc-windows-gnu y MinGW-w64. Configura un compilador C y enlazador para ese destino. Desde la raíz del proyecto ejecuta lo siguiente.

```sh
python prepare.py
rustup target add x86_64-pc-windows-gnu
cargo build --locked --release --target x86_64-pc-windows-gnu
python package.py
```

El ZIP queda en target. El script de preparación descarga exclusivamente las dependencias del emulador desde [fm1-emu en la revisión fijada](https://github.com/joakimeriksson/fm1-emu/tree/80943d68cb508865701e057a755be468e51d8837), comprueba cada archivo contra vendor/SHA256SUMS y rechaza conflictos locales. Cargo usa Cargo.lock. El empaquetador incluye los avisos de licencias y SHA256SUMS.txt. Para verificar el ejecutable en PowerShell usa `Get-FileHash .\JS-UltraRig-Virtual.exe -Algorithm SHA256` y compara con ese archivo.

### Validación automatizada

En Linux x64 se ejecutaron 300 pruebas del emulador y nueve del proyecto, incluida la comprobación del fallo de arranque reproducible al proporcionar el archivo oficial. Todas pasaron. Para repetirlas, señala la copia local autorizada mediante UR141. Si se omite esa variable se omite la comprobación del archivo real dentro de su prueba.

```sh
UR141=/ruta/a141pub_g_app.bin cargo test --locked --workspace --release
cargo run --locked --release -- /ruta/a141pub_g_app.bin
cargo run --locked --release
```

El ejecutable se compiló de forma cruzada y se revisaron las dependencias PE. Quedan sin probar en Windows la ventana, el JIT, los puertos MIDI y el controlador físico ASIO. No se utilizó el Mac ni se realizaron pruebas físicas.

## Licencias y consulta al autor

[UltraRig](https://github.com/manuaguirre9/ultrarig) conserva su [licencia](https://github.com/manuaguirre9/ultrarig/blob/main/LICENSE.md) y sus avisos. El autor describe PolyForm Strict 1.0.0 y excepciones específicas. El uso personal no implica permiso general para modificar el firmware o el editor. El proyecto no incluye esos archivos, código del editor, capturas de amplificadores ni instaladores. El núcleo fm1-emu es de Joakim Eriksson y conserva la licencia MIT en vendor/LICENSE. Las dependencias de terceros conservan sus licencias.

Consulta sugerida para el [autor](https://ultrarig.app/contact?lang=es), pendiente de envío.

> Hola, estoy evaluando en privado la ejecución de UltraRig Alpha 14.1 para Tank-G V2 en un Acer con Windows y ASIO, sin pedalera. La partición de aplicación pública no arranca directamente en el modelo de FM-1. ¿Existe una interfaz de simulación autorizada o una compilación para emulador que pueda utilizar con tu permiso? Me servirían el punto de entrada, el estado inicial, los requisitos del códec y la forma admitida de conectar el editor. No necesito el código fuente ni redistribuir el firmware. Gracias.
