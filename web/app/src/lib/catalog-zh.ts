export const workCopy: Record<string, {title: string; question: string; category: string; description: string; insight: string; note: string}> = {
  'move-the-basis': {
    title: '移动基向量', question: '所有点按同一线性规则变换时的空间形变。', category: '数学',
    description: '水平剪切让网格、两个基向量和一个采样点一起变形。灰色坐标轴固定不动，方便对照变换前后的空间。',
    insight: '矩阵变换了基向量，其余所有点随之移动。', note: '行列式为 1，面积保持不变。长度和角度会变化，两条坐标轴使用同一比例。',
  },
  'make-room': {
    title: '给新元素腾位置', question: '把新元素插进已排序序列的完整步骤。', category: '算法',
    description: '插入排序每次处理一个新元素。向左逐个比较，把较大的元素右移，再将新元素放入空位。两个相等的元素保留原来的顺序。',
    insight: '逐步看清每次比较如何决定下一次移动。', note: '演示固定使用五个元素，计数器记录比较次数与右移次数。',
  },
  'ripple-and-cascade': {
    title: '涟漪与级联', question: '同一组方块的两种错峰延迟方式。', category: '视觉节奏',
    description: '涟漪按方块离中心的距离安排延迟，越远越晚。级联用行号与列号之和计算延迟，让波沿对角线从一个角扫到另一个角。',
    insight: '同一个脉冲配合两种延迟公式。', note: '选框决定先播哪一种。到第 10 秒时网格会切换到另一种。',
  },
  'when-waves-meet': {
    title: '当两道波相遇', question: '两道等幅波叠加时的增强与抵消过程。', category: '数学',
    description: '先看单个位置再观察整条曲线。两道等幅波逐点叠加位移，同相增强，反相抵消。',
    insight: '合成波来自每个位置上的位移之和。', note: '两道波的频率和振幅相同。初始相位决定起点，随后相位走完一个周期。坐标尺度保持固定。',
  },
  'words-keep-time': {
    title: '一眼看懂维护通知', question: '把服务维护公告拆成清晰的三行信息。', category: '排版',
    description: '把一段维护公告拆成三条信息：什么会变、何时生效、哪些功能仍可用。',
    insight: '给读者关心的每一项信息单独留一行。', note: '演示中的服务通知为虚构示例。',
  },
  sketch: {
    title: '赋予几何手绘质感', goal: '不离开矢量语法即可叠加确定性手绘抖动、斜线填充与沸腾帧率。',
    explanation: 'sketch_roughness 用固定种子扰动轮廓，fill_style 在实色、斜线与交叉网格间切换，boil_fps 控制手绘线条的微动节拍。',
    exercise: '把 sketch_passes 从 2 调到 3，或将 boil_fps 改为 12，观察重复渲染仍保持逐像素确定性。',
    rule: '手绘质感用来区隔草图层次或增加温度，不要牺牲文字与图形可读性。',
    alt: '三张纸面卡片并排展示实色填充、斜线填充与交叉网格手绘抖动效果。',
  },
  'text-path': {
    title: '让文字沿曲线流动', goal: '将文本直接绑定到 Path 或 Ellipse 并在弧线上平滑移动。',
    explanation: 'text_path 把文字附着到同级路径上，path_align 控制对齐方式，path_offset 驱动沿路径滑行，path_upright 保证环形标签始终正向可读。',
    exercise: '在闭合椭圆上把 path_offset 从 0 动画到 1，并切换 path_upright 对比阅读体验。',
    rule: '路径文字尽量精简，避开曲率过急的拐角。',
    alt: '左侧文字沿 S 形贝塞尔曲线排布，右侧文字沿圆形轨道正向环绕。',
  },
  'data-coords': {
    title: '在数据空间锚定标注', goal: '直接用数学坐标在 Graph 内定位点位与标签，告别手动像素换算。',
    explanation: '给 Graph 子节点设置 coord: data 后，at 会自动通过坐标系定义域映射；调整画框大小或边距时，标注仍紧贴曲线。',
    exercise: '修改 x_domain 或图表 padding，验证 coord: data 锚点不会偏离曲线。',
    rule: '凡属坐标系内的标注都优先用 coord: data 绑定数学值，而非硬算像素偏移。',
    alt: '函数曲线上的关键点与标注直接锚定在数据坐标中，右侧同步显示坐标读数。',
  },
  mask: {
    title: '用矢量遮罩控制揭示', goal: '用动态 Rect 或 Ellipse 裁剪任意子树，做出利落的擦除与聚光灯转场。',
    explanation: 'Mask 通过 clip: 指定一个直接子节点作为可见窗口；动画化该窗口的 size 或 at，即可在不移动内容本身的情况下揭示画面。',
    exercise: '把聚光灯 Ellipse 换成圆角 Rect，或同时动画化窗口尺寸与位置。',
    rule: '只动画化遮罩窗口本身，避免反向补偿内部每个子元素的位置。',
    alt: '左右两块遮罩画幅分别展示矩形擦除揭示与圆形聚光灯扫过效果。',
  },
};


interface LessonCopy { title: string; goal: string; explanation: string; exercise: string }

export const lessonCopy: Record<string, LessonCopy> = {
  'make-something-move': {
    title: '让形状动起来', goal: '设置起点并指定一个时刻让对象发生变化。',
    explanation: '# 标记指定指令开始时间，方括号指定持续时长，缓入缓出控制过渡速度。',
    exercise: '修改终点位置后再看一遍，观察哪些属性保持不变。',
  },
  'compose-a-scene': {
    title: '组合场景', goal: '让对象按相互关系而不是绝对坐标排列。',
    explanation: 'Row 排列子对象，gap 控制间距。Group 可以让排好的形状作为整体旋转。',
    exercise: '调整间距参数，让整体构图保持平衡。',
  },
  'repeat-with-intent': {
    title: '用一条规则重复', goal: '写一次规则并通过循环应用到整组对象。',
    explanation: '循环生成十二个对象，共用同一个表达式，通过索引依次推迟启动时间。Grid 负责排列。',
    exercise: '调整相邻对象的延迟，比较不同节奏的可读性。',
  },
  'values-drive-motion': {
    title: '用数值驱动运动', goal: '用 always 把连续变化的数值连到画面属性上。',
    explanation: 'always 根据场景时间 t（秒）求值。正弦和余弦计算圆上的位置，拖动进度条与正常播放到同一时刻的位置完全一致。',
    exercise: '改变角速度，观察圆和点之间的位置关系。',
  },
  'structure-time': {
    title: '安排时间', goal: '用时间标记隔开动作，为观众留出阅读停顿。',
    explanation: '三个绝对时间标记依次安排入场，之后对象一起移动。两个动作之间可以留白。',
    exercise: '延长最后一次入场后的停顿，体会画面节奏的变化。',
  },
  'finish-and-share': {
    title: '完成与分享', goal: '让结束帧自带完整信息并导出源码。',
    explanation: '分辨率和时长定义输出。结尾保留主体，最后一帧可以直接作为静图使用。',
    exercise: '下载 AMX 并用本地工具打开。音频和导出功能取决于安装的构建版本。',
  },
  sketch: {
    title: '赋予几何手绘质感', goal: '不离开矢量语法即可叠加确定性手绘抖动、斜线填充与沸腾帧率。',
    explanation: 'sketch_roughness 用固定种子扰动轮廓，fill_style 在实色、斜线与交叉网格间切换，boil_fps 控制手绘线条的微动节拍。',
    exercise: '把 sketch_passes 从 2 调到 3，或将 boil_fps 改为 12，观察重复渲染仍保持逐像素确定性。',
    rule: '手绘质感用来区隔草图层次或增加温度，不要牺牲文字与图形可读性。',
    alt: '三张纸面卡片并排展示实色填充、斜线填充与交叉网格手绘抖动效果。',
  },
  'text-path': {
    title: '让文字沿曲线流动', goal: '将文本直接绑定到 Path 或 Ellipse 并在弧线上平滑移动。',
    explanation: 'text_path 把文字附着到同级路径上，path_align 控制对齐方式，path_offset 驱动沿路径滑行，path_upright 保证环形标签始终正向可读。',
    exercise: '在闭合椭圆上把 path_offset 从 0 动画到 1，并切换 path_upright 对比阅读体验。',
    rule: '路径文字尽量精简，避开曲率过急的拐角。',
    alt: '左侧文字沿 S 形贝塞尔曲线排布，右侧文字沿圆形轨道正向环绕。',
  },
  'data-coords': {
    title: '在数据空间锚定标注', goal: '直接用数学坐标在 Graph 内定位点位与标签，告别手动像素换算。',
    explanation: '给 Graph 子节点设置 coord: data 后，at 会自动通过坐标系定义域映射；调整画框大小或边距时，标注仍紧贴曲线。',
    exercise: '修改 x_domain 或图表 padding，验证 coord: data 锚点不会偏离曲线。',
    rule: '凡属坐标系内的标注都优先用 coord: data 绑定数学值，而非硬算像素偏移。',
    alt: '函数曲线上的关键点与标注直接锚定在数据坐标中，右侧同步显示坐标读数。',
  },
  mask: {
    title: '用矢量遮罩控制揭示', goal: '用动态 Rect 或 Ellipse 裁剪任意子树，做出利落的擦除与聚光灯转场。',
    explanation: 'Mask 通过 clip: 指定一个直接子节点作为可见窗口；动画化该窗口的 size 或 at，即可在不移动内容本身的情况下揭示画面。',
    exercise: '把聚光灯 Ellipse 换成圆角 Rect，或同时动画化窗口尺寸与位置。',
    rule: '只动画化遮罩窗口本身，避免反向补偿内部每个子元素的位置。',
    alt: '左右两块遮罩画幅分别展示矩形擦除揭示与圆形聚光灯扫过效果。',
  },
};


export const techniqueCopy: Record<string, LessonCopy & {rule: string; alt: string}> = {
  reveal: {
    title: '逐步呈现关系', goal: '每次只向观众展示一层关系。',
    explanation: '先出现对象再出现名字，最后才画出连线。分开的 # 标记方便调整阅读顺序。',
    exercise: '把连线出现的时间提前一点，观察观众是否有足够时间看清端点。',
    rule: '在结束帧保留完整图示。', alt: '青色大点与金色小点由细线相连，标签位于各自下方。',
  },
  focus: {
    title: '引导注意力', goal: '强调其中一个元素并保留上下文。',
    explanation: '降低周围元素的透明度，用颜色和下划线标出当前对象，三个元素的位置保持不动。',
    exercise: '换一个被强调的元素，使下划线与明暗变化保持同步。',
    rule: '确保画面上有一个明确的焦点。', alt: '一排三个方块，右侧金色方块带有下划线，另外两个变暗。',
  },
  stagger: {
    title: '安排错峰节奏', goal: '让重复的入场动作形成自然的阅读顺序。',
    explanation: 'stagger 将五个 600 毫秒的淡入依次推迟 300 毫秒。间隔决定何时开始，淡入时长保持相同。',
    exercise: '分别改为 150 毫秒和 600 毫秒，比较动作的重叠程度。',
    rule: '用时间上的错开交代结构。', alt: '五个青色圆形以相同间距排成一行。',
  },
  labels: {
    title: '让标签跟随对象', goal: '让运动中的主体与注释保持稳定对齐。',
    explanation: '点、引线和标签共用一个随时间变化的横坐标。纵向间距固定，移动结束后依然清晰不重叠。',
    exercise: '修改共享表达式里的终点，检查三者是否仍然对齐。',
    rule: '相关位置用同一个表达式派生。', alt: '水平轨道右端有一个点，竖直引线通向上方的标签。',
  },
  sketch: {
    title: '赋予几何手绘质感', goal: '不离开矢量语法即可叠加确定性手绘抖动、斜线填充与沸腾帧率。',
    explanation: 'sketch_roughness 用固定种子扰动轮廓，fill_style 在实色、斜线与交叉网格间切换，boil_fps 控制手绘线条的微动节拍。',
    exercise: '把 sketch_passes 从 2 调到 3，或将 boil_fps 改为 12，观察重复渲染仍保持逐像素确定性。',
    rule: '手绘质感用来区隔草图层次或增加温度，不要牺牲文字与图形可读性。',
    alt: '三张纸面卡片并排展示实色填充、斜线填充与交叉网格手绘抖动效果。',
  },
  'text-path': {
    title: '让文字沿曲线流动', goal: '将文本直接绑定到 Path 或 Ellipse 并在弧线上平滑移动。',
    explanation: 'text_path 把文字附着到同级路径上，path_align 控制对齐方式，path_offset 驱动沿路径滑行，path_upright 保证环形标签始终正向可读。',
    exercise: '在闭合椭圆上把 path_offset 从 0 动画到 1，并切换 path_upright 对比阅读体验。',
    rule: '路径文字尽量精简，避开曲率过急的拐角。',
    alt: '左侧文字沿 S 形贝塞尔曲线排布，右侧文字沿圆形轨道正向环绕。',
  },
  'data-coords': {
    title: '在数据空间锚定标注', goal: '直接用数学坐标在 Graph 内定位点位与标签，告别手动像素换算。',
    explanation: '给 Graph 子节点设置 coord: data 后，at 会自动通过坐标系定义域映射；调整画框大小或边距时，标注仍紧贴曲线。',
    exercise: '修改 x_domain 或图表 padding，验证 coord: data 锚点不会偏离曲线。',
    rule: '凡属坐标系内的标注都优先用 coord: data 绑定数学值，而非硬算像素偏移。',
    alt: '函数曲线上的关键点与标注直接锚定在数据坐标中，右侧同步显示坐标读数。',
  },
  mask: {
    title: '用矢量遮罩控制揭示', goal: '用动态 Rect 或 Ellipse 裁剪任意子树，做出利落的擦除与聚光灯转场。',
    explanation: 'Mask 通过 clip: 指定一个直接子节点作为可见窗口；动画化该窗口的 size 或 at，即可在不移动内容本身的情况下揭示画面。',
    exercise: '把聚光灯 Ellipse 换成圆角 Rect，或同时动画化窗口尺寸与位置。',
    rule: '只动画化遮罩窗口本身，避免反向补偿内部每个子元素的位置。',
    alt: '左右两块遮罩画幅分别展示矩形擦除揭示与圆形聚光灯扫过效果。',
  },
};

