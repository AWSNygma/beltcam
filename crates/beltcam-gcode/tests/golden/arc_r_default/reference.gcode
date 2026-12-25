; half circle with R word: from X10 Y0 to X-10 Y0, CCW, R10 -> passes through X0 Y10
G21
G90
G0 X0 Y0 Z3
G0 X10 Y0 F2000
G1 Z-1 F250
G3 X-10 Y0 R10 F600
G1 X10 Y0
G0 Z3
M30