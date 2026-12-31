// A library in C for fractal.fire. In a window where the compiler works, one of these makes it:
//   cl /O2 /LD fractal.c
//   gcc -O2 -shared -o fractal.dll fractal.c
//   clang -O2 -shared -o fractal.dll fractal.c
// On Linux:
//   gcc -O2 -shared -fPIC -o libfractal.so fractal.c

#ifdef _WIN32
#define OFFER __declspec(dllexport)
#else
#define OFFER
#endif

typedef struct { double x, y, width; } View;

// How many steps each point takes to leave the circle, row by row.
OFFER void fractal(const View *view, int columns, int rows, int most, unsigned char *out) {
    double step = view->width / columns;
    for (int row = 0; row < rows; row++) {
        for (int column = 0; column < columns; column++) {
            // Characters in a terminal are twice as high as wide.
            double cx = view->x + (column - columns / 2) * step;
            double cy = view->y + (row - rows / 2) * step * 2;
            double x = 0, y = 0;
            int n = 0;
            while (n < most && x * x + y * y < 4) {
                double next = x * x - y * y + cx;
                y = 2 * x * y + cy;
                x = next;
                n++;
            }
            out[row * columns + column] = (unsigned char)n;
        }
    }
}
