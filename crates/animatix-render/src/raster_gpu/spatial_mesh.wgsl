struct Params { x:vec4f, y:vec4f, z:vec4f, color:vec4f, light:vec4f }
@group(0) @binding(0) var<uniform> params: Params;
struct Vertex { @builtin(position) position:vec4f, @location(0) color:vec4f }
@vertex fn vs(@location(0) pos:vec3f,@location(1) normal:vec3f)->Vertex{
    let p=vec4f(pos,1.);
    var color=params.color;
    if params.light.w>0. {
        let shade=pow(.4+.6*max(0.,dot(normal,params.light.xyz)),1./2.2);
        color=vec4f(floor(color.rgb*shade*255.)/255.,color.a);
    }
    return Vertex(vec4f(dot(params.x,p),dot(params.y,p),dot(params.z,p),1.),color);
}
@fragment fn fs(v:Vertex)->@location(0) vec4f{return v.color;}
