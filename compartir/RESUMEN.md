# JS UltraRig: resumen para el autor de UltraRig

JS UltraRig es un programa de aficionado para Windows y Mac, con plugin para DAW, que hace funcionar UltraRig en el computador. **No es oficial**, no tiene fines de lucro y no está publicado: el código está en un repositorio privado.

Sirve para tocar con UltraRig sin la pedalera, o con una Tank-G o una Cube Baby enchufada como interfaz de audio. Si la pedalera lleva un UltraRig reciente, sus botones manejan las pedaleras del computador.

## Cómo funciona

1. La primera vez descarga UltraRig de tus publicaciones en GitHub (o instala tu paquete oficial) y comprueba los archivos. El programa no lleva dentro ningún archivo de UltraRig.
2. Un emulador del chip de la Tank-G V2 (fm1-emu, de Joakim Eriksson, licencia MIT, con cambios míos) ejecuta tu firmware. El firmware no se modifica ni se parchea: se descodifica solo en memoria, como hace el chip al cargarlo.
3. La guitarra entra y sale por la interfaz de audio del computador.
4. Se muestra tu editor, con un adaptador encima.
5. Alrededor hay código propio: varias pedaleras virtuales, más bancos, capturas NAM adicionales y el plugin.

## Lo que hace sobre tu editor

El archivo del editor no se cambia, pero se carga con un adaptador que:

- le da un puerto serie que va a la pedalera virtual;
- la primera vez lo deja en español, sin el recorrido inicial y sin su aviso de versiones nuevas (de eso avisa el programa);
- antes de apagar una pedalera virtual, mira en la página si hay algo sin guardar o a medio copiar;
- cuando la cadena dice que está llena, mueve el ampli, que el editor ya no muestra, para llegar a los 16 bloques que admite el firmware;
- hace otros ajustes menores para que conviva con la ventana del programa.

Salvo el puerto serie, sin el que el editor no puede conectarse, cualquiera de esos cambios se puede quitar si lo prefieres.

Tu botón de reporte sigue igual. El registro de uso de tu editor, en cambio, no se envía desde JS UltraRig. La barra y los ajustes de mi programa usan los colores de tu editor; si prefieres que se distingan, los cambio.

## Las órdenes a la pedalera

JS UltraRig le habla a la pedalera por su consola, como lo hace tu editor:

- A cada pedalera virtual le pregunta, por ejemplo, en qué preset está y cómo se llaman los presets.
- Si usas una Tank-G o una Cube Baby real como interfaz (o hay una enchufada mientras usas el plugin en un DAW), le manda órdenes para dejar en pausa su sonido y, donde se puede, usar sus botones. Al soltarla le devuelve sus ajustes; si se desconecta o el programa se corta antes, algunos pueden quedar cambiados hasta que vuelva a conectarse con JS UltraRig. No guarda presets en ella ni le graba firmware. Con el programa de fábrica usa las órdenes de su propio editor.

Sé que consideras esa comunicación parte interna de UltraRig: vi que le pediste a otra persona que no publicara un añadido que la usaba. Por eso te lo cuento antes de compartir nada.

## Qué puede y qué no, comparado con la pedalera

| | UltraRig en la pedalera | JS UltraRig |
|---|---|---|
| Efectos, presets, escenas, capturas NAM y cajas (IR) | Sí | Sí, es el mismo firmware |
| Modelos | Tank-G, Tank-B, Black Box, Tank Mini, Cube Baby | Solo como Tank-G V2 |
| Tocar sin computador | Sí | No |
| Perillas y botones de pie | Sí | Sin perillas. Botones solo con una pedalera real con un UltraRig reciente; con un controlador MIDI se cambian presets |
| Bluetooth: apps del teléfono, música y MIDI | Sí | No |
| Grabar por USB como tarjeta de sonido | Sí | No; se graba con el plugin |
| Instalar, actualizar o volver a fábrica una pedalera | Sí, con tu instalador | No: no graba firmware en ninguna |
| Más de 16 bloques a la vez | No | Sí, con varias pedaleras virtuales |
| Bancos | La memoria de la pedalera (32 presets) | Las memorias que se quieran |
| Capturas NAM adicionales antes de la pedalera | No | Sí, A1 y A2 |
| Como plugin dentro de un DAW | No | Sí, VST3 y Audio Unit |
| Uso de CPU que muestra tu editor | El real | Marca menos: un preset hecho aquí puede ser demasiado pesado para una pedalera |
| Retardo | El de la pedalera | Mayor: se suma el del computador y la interfaz |
| Sonido | El de referencia | No lo he comparado con una Tank-G real |

## En qué se diferencia, y cómo

- **Varias pedaleras:** son varias pedaleras virtuales, cada una con su UltraRig, en cadena o en paralelo. Los límites de tu firmware no cambian: cada una tiene como mucho 16 bloques y uno de captura.
- **Bancos:** el programa guarda varias memorias de la pedalera y cambia entre ellas.
- **Capturas adicionales:** las procesa código aparte (una biblioteca libre, licencia MIT) antes de que la señal entre en tu firmware.
- **Plugin:** dentro del DAW se abre la misma ventana que en la app, con tus editores; las pedaleras las lleva aparte el mismo programa, sin ventana propia.

## Cómo se hizo

Es un proyecto personal de diciembre de 2026, hecho con ayuda de asistentes de inteligencia artificial (ChatGPT y Claude). Partí de ese emulador, le añadí lo que faltaba para la Tank-G y lo optimicé, mirando cómo trabaja tu firmware, para que llegue a tiempo.

Para lograrlo tuve que estudiar tu firmware y tu editor: cómo va codificado, qué órdenes contesta y dónde guarda los bancos, para pasarlos de una versión a otra. En el repositorio no hay archivos ni código tuyos copiados.

Se prueba con pruebas automáticas que arrancan tu firmware. Usé versiones anteriores como plugin en Live 12, en un Mac, y como app en un PC con Windows 11; la última todavía no la probé ahí. Sin probar: ninguna pedalera real como interfaz, la comparación con una Tank-G real, las capturas NAM adicionales con capturas reales (solo con las de ejemplo) y versiones de macOS anteriores a la 15.

El programa no recoge datos: por internet solo consulta y descarga tus versiones en GitHub.

## Lo que me comprometo a hacer

- No cobrar nada, ni ahora ni después, y no poner publicidad.
- No incluir ni repartir archivos de UltraRig: cada persona los descarga de ti.
- Sugerir a cada usuario nuevo, al terminar de instalar, que te invite un café, con tu enlace. Yo no recibo nada.
- Decir claramente que no es oficial, y avisar de que sus fallos no se te manden con «Enviar reporte».
- No publicar el código. Quien reciba el programa podrá usarlo sin fines comerciales, pero no cambiarlo ni repartirlo (PolyForm Strict 1.0.0, la misma licencia que usas tú).
- Cambiar el nombre, quitar cualquier función o no compartirlo si me lo pides.

## Lo que te pido

Tu permiso por escrito para:

1. que JS UltraRig ejecute tu firmware en un emulador y muestre tu editor con ese adaptador;
2. que le mande órdenes a la pedalera, virtual o conectada, como las de tu editor;
3. usar el nombre «JS UltraRig», o el que prefieras;
4. dárselo gratis a otras personas, para uso no comercial.

Lo compartiría así: [dónde y con quién].

Y si algo te parece mal, o quieres ponerle condiciones, dímelo.
