; the 50x50 test square written with G91 relative moves (same path as square.gcode)
G21
G90
G0 Z5
G0 X0 Y0
G0 X10 Y10
G91
G1 Z-6.5 F300
G1 X50 F1000
G1 Y50
G1 X-50
G1 Y-50
G1 Z-1.5 F300
G1 X50 F1000
G1 Y50
G1 X-50
G1 Y-50
G90
G0 Z5
G0 X0 Y0
M30
