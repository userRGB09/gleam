// Shader visualizers: Shadertoy-style (.frag / .glsl with mainImage) and
// GLSL Sandbox-style (main + gl_FragColor) fragment shaders, drawn with
// WebGL in a sandboxed frame.
//
// - The music arrives as iChannel0, Shadertoy's audio layout: a 512 x 2
//   texture with the spectrum in the top row and the waveform below, plus
//   gleamBass, gleamMid, gleamTreble, gleamLevel and gleamBeat (0..1).
// - A shader that doesn't compile never replaces the one playing: the error
//   is reported and the next shader is tried.
// - Each swap deletes the old program; the drawing size shrinks by itself
//   if a shader is too heavy for the graphics chip.

const SHADER_HOST = `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'">
<style>html,body{margin:0;height:100%;overflow:hidden;background:#000}canvas{display:block;width:100%;height:100%}</style></head>
<body><canvas id="c"></canvas><script>
(function(){
  var canvas=document.getElementById('c');
  var gl=canvas.getContext('webgl2',{antialias:false,premultipliedAlpha:false}), v2=!!gl;
  if(!gl) gl=canvas.getContext('webgl',{antialias:false});
  function say(m){ parent.postMessage(m,'*'); }
  if(!gl){ say({type:'shader-error', message:'Shaders need WebGL, which this computer’s graphics don’t offer.'}); return; }
  var quad=gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, quad);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1,-1,1,-1,-1,1,-1,1,1,-1,1,1]), gl.STATIC_DRAW);
  // the music: 512 x 2, spectrum above, waveform below
  var tex=gl.createTexture(), audio=new Uint8Array(512*2);
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.LUMINANCE, 512, 2, 0, gl.LUMINANCE, gl.UNSIGNED_BYTE, audio);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  var prog=null, loc={}, frame=null, t0=performance.now(), last=t0, count=0, scale=1, slow=0, beat=0, mouse=[0,0];
  var UNI=[['vec3','iResolution'],['float','iTime'],['float','iTimeDelta'],['int','iFrame'],['vec4','iMouse'],['vec4','iDate'],['float','iSampleRate'],['sampler2D','iChannel0'],
    ['float','gleamBass'],['float','gleamMid'],['float','gleamTreble'],['float','gleamLevel'],['float','gleamBeat']];
  function compile(type, src){
    var s=gl.createShader(type); gl.shaderSource(s, src); gl.compileShader(s);
    if(!gl.getShaderParameter(s, gl.COMPILE_STATUS)){ var log=gl.getShaderInfoLog(s)||'unknown error'; gl.deleteShader(s); throw new Error(log.split('\\n').filter(Boolean).slice(0,3).join(' ')); }
    return s;
  }
  function build(code){
    code=String(code).replace(/^\\s*#version.*$/mg,'');
    var toy=/\\bmainImage\\s*\\(/.test(code), es3=v2 && (toy || /\\bout\\s+vec4\\b/.test(code) || /\\btexture\\s*\\(/.test(code)) && !/gl_FragColor/.test(code);
    var have=function(n){ return new RegExp('uniform\\\\s+(?:\\\\w+\\\\s+)?\\\\w+\\\\s+'+n+'\\\\b').test(code); };
    var head=(es3?'#version 300 es\\n':'')+'precision highp float;\\nprecision highp int;\\n';
    UNI.forEach(function(u){ if(!have(u[1])) head+='uniform '+u[0]+' '+u[1]+';\\n'; });
    var body;
    if(toy){
      body=es3 ? head+'#define texture2D texture\\nout vec4 gleamFrag;\\n'+code+'\\nvoid main(){ vec4 c=vec4(0.0,0.0,0.0,1.0); mainImage(c, gl_FragCoord.xy); gleamFrag=vec4(c.rgb,1.0); }'
               : head+'#define texture texture2D\\n'+code+'\\nvoid main(){ vec4 c=vec4(0.0,0.0,0.0,1.0); mainImage(c, gl_FragCoord.xy); gl_FragColor=vec4(c.rgb,1.0); }';
    } else body=head+code;
    var vs=compile(gl.VERTEX_SHADER, es3 ? '#version 300 es\\nin vec2 p; void main(){ gl_Position=vec4(p,0.0,1.0); }' : 'attribute vec2 p; void main(){ gl_Position=vec4(p,0.0,1.0); }');
    var fs;
    try { fs=compile(gl.FRAGMENT_SHADER, body); } catch(e){ gl.deleteShader(vs); throw e; }
    var p=gl.createProgram(); gl.attachShader(p, vs); gl.attachShader(p, fs); gl.bindAttribLocation(p, 0, 'p'); gl.linkProgram(p);
    gl.deleteShader(vs); gl.deleteShader(fs);
    if(!gl.getProgramParameter(p, gl.LINK_STATUS)){ var log=gl.getProgramInfoLog(p); gl.deleteProgram(p); throw new Error(log||'link failed'); }
    var l={};
    UNI.concat([['float','time'],['vec2','resolution'],['vec2','mouse']]).forEach(function(u){ l[u[1]]=gl.getUniformLocation(p, u[1]); });
    return {p:p, l:l};
  }
  addEventListener('message', function(e){
    var m=e.data||{};
    if(m.type==='frame'){ frame=m.frame; return; }
    if(m.type!=='shader') return;
    try{
      var b=build(m.code);
      if(prog) gl.deleteProgram(prog);
      prog=b.p; loc=b.l; t0=performance.now(); count=0; scale=1; slow=0;
      say({type:'shader-loaded', name:m.name});
    }catch(err){ say({type:'shader-error', name:m.name, message:String(err && err.message || err)}); }
  });
  addEventListener('mousemove', function(e){ mouse=[e.clientX, innerHeight-e.clientY]; });
  canvas.addEventListener('webglcontextlost', function(e){ e.preventDefault(); prog=null; });
  function loop(now){
    requestAnimationFrame(loop);
    if(!prog || gl.isContextLost()) return;
    var dt=Math.min(0.1,(now-last)/1000); last=now;
    // too heavy: draw fewer pixels
    if(dt>0.04){ if(++slow>30 && scale>0.3){ scale*=0.75; slow=0; } } else slow=Math.max(0,slow-1);
    var d=Math.min(window.devicePixelRatio||1, 1920/Math.max(1,innerWidth))*scale;
    var w=Math.max(1,Math.round(innerWidth*d)), h=Math.max(1,Math.round(innerHeight*d));
    if(canvas.width!==w||canvas.height!==h){ canvas.width=w; canvas.height=h; }
    gl.viewport(0,0,w,h);
    var bands=frame&&frame.bands||[], wave=frame&&frame.wave||[], n=bands.length;
    for(var i=0;i<512;i++){
      var x=n ? i*(n-1)/511 : 0, k=Math.floor(x), f=x-k, v=n ? (bands[k]||0)*(1-f)+(bands[Math.min(n-1,k+1)]||0)*f : 0;
      audio[i]=Math.max(0,Math.min(255,Math.round(v*255)));
      var wv=wave.length ? wave[Math.floor(i*wave.length/512)] : 0;
      audio[512+i]=Math.max(0,Math.min(255,Math.round(128+wv*127)));
    }
    var avg=function(a,b){ var s=0,c=0; for(var j=Math.floor(a*n);j<Math.max(Math.floor(a*n)+1,Math.floor(b*n));j++){ s+=bands[j]||0; c++; } return c?s/c:0; };
    beat=frame&&frame.beat ? 1 : beat*0.9;
    gl.useProgram(prog);
    gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 512, 2, gl.LUMINANCE, gl.UNSIGNED_BYTE, audio);
    var t=(now-t0)/1000, dd=new Date();
    var set=function(n2,fn){ if(loc[n2]!=null) fn(loc[n2]); };
    set('iResolution',function(L){ gl.uniform3f(L,w,h,1); }); set('resolution',function(L){ gl.uniform2f(L,w,h); });
    set('iTime',function(L){ gl.uniform1f(L,t); }); set('time',function(L){ gl.uniform1f(L,t); });
    set('iTimeDelta',function(L){ gl.uniform1f(L,dt); }); set('iFrame',function(L){ gl.uniform1i(L,count); });
    set('iMouse',function(L){ gl.uniform4f(L,mouse[0]*d,mouse[1]*d,0,0); }); set('mouse',function(L){ gl.uniform2f(L,mouse[0]/innerWidth,mouse[1]/innerHeight); });
    set('iDate',function(L){ gl.uniform4f(L,dd.getFullYear(),dd.getMonth(),dd.getDate(),dd.getHours()*3600+dd.getMinutes()*60+dd.getSeconds()); });
    set('iSampleRate',function(L){ gl.uniform1f(L,44100); }); set('iChannel0',function(L){ gl.uniform1i(L,0); });
    set('gleamBass',function(L){ gl.uniform1f(L,avg(0,0.12)); }); set('gleamMid',function(L){ gl.uniform1f(L,avg(0.12,0.5)); });
    set('gleamTreble',function(L){ gl.uniform1f(L,avg(0.5,1)); }); set('gleamLevel',function(L){ gl.uniform1f(L,frame?frame.level||0:0); });
    set('gleamBeat',function(L){ gl.uniform1f(L,beat); });
    gl.bindBuffer(gl.ARRAY_BUFFER, quad); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0,2,gl.FLOAT,false,0,0);
    gl.drawArrays(gl.TRIANGLES,0,6);
    count++;
  }
  requestAnimationFrame(loop);
  say({type:'shader-host'});
})();
<\/script></body></html>`;

const SHADERS = { list: [], i: 0, timer: 0, ready: false, auto: true, bad: new Set() };

async function mountShaders() {
  const f = document.createElement("iframe");
  f.setAttribute("sandbox", "allow-scripts");
  f.setAttribute("title", "Shaders");
  SHADERS.ready = false;
  f.srcdoc = SHADER_HOST;
  ($("fs").hidden ? $("viz-wrap") : $("fs-stage")).appendChild(f);
  NP.frame = f;
  const own = await invoke("shader_list").catch(() => []);
  const built = await fetch("viz/shaders/index.json").then((r) => r.json()).catch(() => []);
  SHADERS.list = [...own.map((n) => ({ name: n, own: true })), ...built.map((n) => ({ name: n }))];
}

async function shaderLoad(i) {
  if (!SHADERS.ready || !NP.frame || !SHADERS.list.length) return;
  // skip ones that failed before; stop if all of them did
  for (let k = 0; k < SHADERS.list.length; k++) {
    SHADERS.i = (i + k + SHADERS.list.length) % SHADERS.list.length;
    if (!SHADERS.bad.has(SHADERS.list[SHADERS.i].name)) break;
    if (k === SHADERS.list.length - 1) return;
  }
  const it = SHADERS.list[SHADERS.i];
  let code = "";
  try {
    code = it.own ? await invoke("shader_text", { name: it.name }) : await fetch(`viz/shaders/${encodeURIComponent(it.name)}.frag`).then((r) => r.text());
  } catch (e) { SHADERS.bad.add(it.name); return shaderLoad(SHADERS.i + 1); }
  NP.frame.contentWindow.postMessage({ type: "shader", name: it.name, code }, "*");
  clearTimeout(SHADERS.timer);
  if (SHADERS.auto) SHADERS.timer = setTimeout(() => shaderLoad(SHADERS.i + 1), 30000);
}

window.addEventListener("message", (e) => {
  const m = e.data || {};
  if (!NP.frame || e.source !== NP.frame.contentWindow) return;
  if (m.type === "shader-host") {
    SHADERS.ready = true;
    shaderLoad(Math.floor(Math.random() * Math.max(1, SHADERS.list.length)));
  } else if (m.type === "shader-loaded") {
    milkShow(m.name);
  } else if (m.type === "shader-error") {
    if (m.name) {
      SHADERS.bad.add(m.name);
      setStatus(`The shader “${m.name}” didn't compile (${m.message}). Skipping it.`);
      setTimeout(() => shaderLoad(SHADERS.i + 1), 300);
    } else setStatus(m.message);
  }
});
