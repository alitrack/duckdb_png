SET threads=1;
CREATE TEMP VIEW panels AS SELECT * FROM '../faa-wasm/still.parquet';
COPY (
 SELECT px,py,
 trunc((1+a)/2*(1-least(alt,50000)/50000)*255)::INT & 255,
 trunc(a*greatest(0,least(alt,5000))/5000*255)::INT & 255,
 trunc(greatest(0,least(speed,700))/700*255)::INT & 255
 FROM (SELECT *,pow(least(c/20,1),0.2) AS a FROM panels)
) TO 'target/still.png' (FORMAT PNG, WIDTH 1024, HEIGHT 1024);

CREATE TEMP TABLE points AS SELECT * REPLACE(alt::DOUBLE AS alt,speed::DOUBLE AS speed)
 FROM '../faa-wasm/data/*.parquet' WHERE px<1456 AND py<840;
CREATE TEMP VIEW decoration AS
WITH activity AS (SELECT frame AS bar,sum(c)/max(sum(c)) over() AS share FROM points GROUP BY frame),
timeline AS (SELECT t,30+1396*bar::INT//288 xa,30+1396*(bar::INT+1)//288 xb,trunc(share*48)::INT h,
 CASE WHEN bar=t THEN 255+200*256+80*65536 WHEN bar<t THEN 110*65793 ELSE 55*65793 END rgb FROM activity CROSS JOIN range(288) f(t)),
font AS (SELECT * FROM (VALUES ('0', '111101101101111'),
('1', '010110010010111'),
('2', '111001111100111'),
('3', '111001111001111'),
('4', '101101111001001'),
('5', '111100111001111'),
('6', '111100111101111'),
('7', '111001001001001'),
('8', '111101111101111'),
('9', '111101111001111'),
(':', '000010000010000'),
('.', '000000000000010'),
('-', '000000111000000'),
(' ', '000000000000000'),
('A', '010101111101101'),
('B', '110101110101110'),
('C', '111100100100111'),
('D', '110101101101110'),
('E', '111100110100111'),
('F', '111100110100100'),
('G', '111100101101111'),
('I', '111010010010111'),
('N', '110101101101101'),
('O', '010101101101010'),
('P', '111101111100100'),
('R', '110101110101101'),
('S', '111100111001111'),
('T', '111010010010010'),
('U', '101101101101111'),
('V', '101101101101010'),
('X', '101101010101101'),
('Y', '101101010010010')) g(letter,bits)),
frames AS (SELECT t, timestamp '2026-11-13' + t*interval '5 minutes' AS et FROM range(288) f(t)),
labels AS (
 SELECT t,20 x0,16 y0,4 s,'FAA OUTAGE - FRIDAY NOV 13 2026' AS txt,16777215 rgb FROM frames
 UNION ALL SELECT t,20,44,4,strftime(et,'%H:%M ET   ')||strftime(et+interval '5 hours','%H:%M UTC'),255+210*256+110*65536 FROM frames
 UNION ALL SELECT t,1340,818,2,'ADSB.EXPOSED',150*65793 FROM frames
 UNION ALL SELECT t,10+1396*hr//24,912,2,printf('%02d:00',hr),150*65793 FROM frames CROSS JOIN range(0,25,3) q(hr)),
glyphs AS (SELECT t,x0+((i-1)*4+k%3)*s AS x,y0+k//3*s AS y,s,rgb FROM labels CROSS JOIN LATERAL range(1,length(txt)+1) a(i)
 JOIN font ON substr(txt,i,1)=letter CROSS JOIN range(15) b(k) WHERE substr(bits,k+1,1)='1')
SELECT (t*1354080+(906-dy)*1456+x)::UINTEGER AS pos,rgb::UINTEGER AS rgb FROM timeline CROSS JOIN LATERAL range(xa,xb) u(x) CROSS JOIN LATERAL range(h+1) v(dy)
UNION ALL SELECT (t*1354080+(y+dy)*1456+x+dx)::UINTEGER,rgb::UINTEGER FROM glyphs CROSS JOIN LATERAL range(s) u(dx) CROSS JOIN LATERAL range(s) v(dy);
COPY (
 WITH totals AS (SELECT px,py,sum(c) n FROM points GROUP BY px,py),
 shades AS (SELECT px,py,trunc(pow(ln(1+n)/ln(1+max(n) over()),1.5)*55)::INT v FROM totals),
 layers AS (
 SELECT -1 t,0 layer,px::INT x,py::INT y,v r,v g,v b FROM shades WHERE v>=4
 UNION ALL SELECT frame,1,px,py,
 round_even((1+a)/2*(1-least(alt,50000)/50000)*255,0)::INT & 255,
 round_even(a*greatest(0,least(alt,5000))/5000*255,0)::INT & 255,
 round_even(greatest(0,least(speed,700))/700*255,0)::INT & 255
 FROM (SELECT *,pow(least(c/30,1),0.2) AS a FROM points)
 UNION ALL SELECT (pos//1354080)::INT,2,(pos%1456)::INT,(pos%1354080//1456)::INT,
 (rgb&255)::INT,((rgb>>8)&255)::INT,((rgb>>16)&255)::INT FROM decoration)
 SELECT t,x,y,r,g,b FROM layers ORDER BY t,layer
) TO 'target/day.png' (FORMAT PNG, WIDTH 1456, HEIGHT 930, FRAMES 288, FRAME_MS 80, LOOP 0);
