slint::slint! { #[edition = "1.19"]
import { LineEdit, ComboBox, CheckBox, ListView, AboutSlint } from "std-widgets.slint";
export struct DataRow { a:string,b:string,c:string,d:string,e:string }
export struct Tick { pos:float, label:string }
export struct Entry { name:string, note:string, kind:string, active:bool, logged:bool, evented:bool }
export struct Pen { name:string, note:string, shade:color, active:bool, reading:string, stamp:string, low:string, high:string, mean:string, count:string }
component Label inherits Text {
    font-size: 13px; color:#41596a; vertical-alignment:center; overflow:elide;
}
component ResultLine inherits Rectangle {
    in property<DataRow> cells;
    in property<int> mode;
    in property<bool> head:false;
    height:34px;
    HorizontalLayout { padding-left:14px;padding-right:25px;spacing:12px;
        Label {text:root.cells.a;horizontal-stretch:1;font-weight:root.head ? 600 : 400;color:#153945;}
        Label {text:root.cells.b;width:root.mode==2 ? 220px : 170px;horizontal-alignment:right;}
        Label {text:root.cells.c;width:root.mode==2 ? 225px : 170px;horizontal-alignment:right;}
        if root.mode!=2:Label {text:root.cells.d;width:126px;horizontal-alignment:right;}
        if root.mode!=2:Label {text:root.cells.e;width:148px;horizontal-alignment:right;}
    }
}
component Cmd inherits Rectangle {
    in property<string> caption;
    in property<bool> primary:false;
    in property<bool> dark:false;
    in property<bool> blocked:false;
    callback fire();
    min-height:32px; preferred-height:34px;max-height:36px;
    min-width:txt.preferred-width + 22px;
    border-radius:5px;
    background: pad.pressed ? #125652 : primary ? (pad.has-hover ? #0c9588 : #087b73) : dark ? (pad.has-hover ? #2c5562 : #1c404c) : (pad.has-hover ? #ddefed : #ffffff);
    border-width:1px; border-color:primary ? #087b73 : dark ? #365661 : #cddae0;
    opacity:blocked ? 0.5 : 1;
    txt := Text { text:root.caption; font-size:13px; color:root.primary || root.dark || pad.pressed ? #ffffff : #234652; vertical-alignment:center;horizontal-alignment:center; }
    pad := TouchArea {enabled:!root.blocked; mouse-cursor:MouseCursor.pointer; clicked=>{root.fire();}}
}
component Field inherits Rectangle {
    in property<string> title;
    in-out property<string> value;
    in property<string> hint;
    callback pick();
    height:54px;
    VerticalLayout {
        spacing:3px;
        Label { text:root.title; height:18px; }
        HorizontalLayout { spacing:8px;
            LineEdit { text <=> root.value; placeholder-text:root.hint; horizontal-stretch:1; }
            Cmd {caption:"浏览…";fire=>{root.pick();}}
        }
    }
}
component Col inherits Label {
    horizontal-alignment:right; font-size:13px; width:86px;
}
export component Desk inherits Window {
    title:"LGH 历史趋势与报表   ·   0.5.3";
    icon:@image-url("../assets/app-icon.png");
    preferred-width:1340px;preferred-height:850px;min-width:1040px;min-height:680px;
    default-font-family:"Microsoft YaHei UI";default-font-size:14px;
    background:#eef3f5;
    in-out property<int> tab:0;
    in-out property<bool> full;
    in-out property<bool> busy;
    in-out property<bool> running;
    in-out property<string> status:"准备就绪";
    in-out property<string> project;
    in-out property<string> history;
    in-out property<string> points;
    in-out property<string> output;
    in-out property<string> dbfile;
    in-out property<string> single;
    in-out property<string> start;
    in-out property<string> end;
    in-out property<string> step;
    in-out property<string> csv-step:"60";
    in-out property<string> ymin;
    in-out property<string> ymax;
    in-out property<int> style-idx;
    in-out property<bool> follow;
    in-out property<string> source:"LGH 历史目录";
    in-out property<string> tally:"未选择点位";
    in-out property<string> filter;
    in-out property<int> scope;
    in-out property<int> sort-idx;
    in-out property<bool> descending;
    in-out property<string> page-count;
    in-out property<[Entry]> tags;
    in-out property<[Pen]> pens;
    in-out property<string> data-info;
    in-out property<[DataRow]> data-lines;
    in-out property<int> view;
    in-out property<string> dictionary;
    in-out property<string> output-note;
    in-out property<image> graph;
    in-out property<[Tick]> xlabels;
    in-out property<[Tick]> ylabels;
    in-out property<string> caption;
    in-out property<string> cursor-label;
    in-out property<string> empty:"从点位字典选择标签，或打开已有数据集";
    in-out property<bool> locked;
    in-out property<float> cx:-1;
    in-out property<float> cy:-1;
    in-out property<float> anchor:-1;
    out property<int> plot-width: canvas.width / 1px;
    out property<int> plot-height: canvas.height / 1px;
    out property<int> action-clearance: (status-bar.absolute-position.y - trend-actions.absolute-position.y - trend-actions.height) / 1px;
    callback action(string);
    callback toggle(int);
    callback pen-action(int,bool);
    callback track(float,float,int);
    VerticalLayout {
        spacing:0px;
        Rectangle {height:54px;background:#122e3b;
            HorizontalLayout {padding-left:19px;padding-right:18px;padding-top:9px;padding-bottom:9px;spacing:9px;alignment:stretch;
                Text {text:"LGH";font-size:23px;font-weight:800;color:#50dec1;vertical-alignment:center;width:54px;}
                Text {text:"历史趋势与报表";font-weight:600;font-size:17px;color:white;vertical-alignment:center;width:150px;}
                for item[i] in ["历史趋势","点位字典","报表与数据","工程设置","关于"]: Cmd {
                    caption:item; dark:true;primary:root.tab==i;blocked:root.busy && root.tab!=i;
                    fire=>{root.tab=i;root.action("tab");}
                }
                Rectangle {horizontal-stretch:1;}
                Label {text:root.source+"    /    "+root.tally;color:#c0e0df;horizontal-alignment:right;min-width:210px;}
                Cmd {caption:root.full ? "退出全屏" : "全屏";dark:true;fire=>{root.action("full");}}
            }
        }
        if root.tab==0 || root.tab==2 : Rectangle {
            height:61px;background:white;
            HorizontalLayout {padding-left:18px;padding-right:18px;spacing:9px;padding-top:13px;padding-bottom:13px;
                Label {text:"开始";} LineEdit {enabled:!root.busy;text <=> root.start;min-width:170px;horizontal-stretch:1;}
                Label {text:"结束";} LineEdit {enabled:!root.busy;text <=> root.end;min-width:170px;horizontal-stretch:1;}
                if root.tab==0: Label {text:"显示间隔 / 秒";}
                if root.tab==0: LineEdit {enabled:!root.busy;text <=> root.step;placeholder-text:"自动";width:72px;}
                if root.tab==2: Label {text:"导出间隔 / 秒";}
                if root.tab==2: LineEdit {enabled:!root.busy;text <=> root.csv-step;width:78px;}
                Cmd {caption:root.tab==0 ? "查询趋势" : "更新统计";primary:true;blocked:root.busy;fire=>{root.action(root.tab==0 ? "query" : "stats");}}
                Cmd {caption:"10 分钟";blocked:root.busy;fire=>{root.action("10m");}}
                Cmd {caption:"1 小时";blocked:root.busy;fire=>{root.action("1h");}}
                Cmd {caption:"整日";blocked:root.busy;fire=>{root.action("day");}}
            }
        }
        trend-page := Rectangle { visible:root.tab==0;min-height:0px;max-height:root.tab==0 ? 10000px : 0px;vertical-stretch:root.tab==0 ? 1 : 0;
          VerticalLayout {padding-left:16px;padding-right:16px;spacing:8px;
            HorizontalLayout {height:47px;spacing:6px;padding-top:9px;padding-bottom:3px;
                for cmd[i] in ["前移","后移","放大","缩小","复位"]: Cmd {caption:cmd;blocked:root.busy;fire=>{root.action(cmd);}}
                CheckBox {enabled:!root.busy;text:"跟随 30s";checked <=> root.follow;toggled=>{root.action("follow");}}
                Rectangle {horizontal-stretch:1;}
                Label {text:"纵轴";} LineEdit {enabled:!root.busy;text <=> root.ymin;placeholder-text:"下限";width:79px;}
                LineEdit {enabled:!root.busy;text <=> root.ymax;placeholder-text:"上限";width:79px;}
                Cmd {caption:"应用";fire=>{root.action("redraw");}}
                Cmd {caption:"自动";fire=>{root.ymin="";root.ymax="";root.action("redraw");}}
                ComboBox {enabled:!root.busy;model:["阶梯线","折线","采样点"];current-index <=> root.style-idx;selected(v)=>{root.action("redraw");} width:105px;}
                Cmd {caption:"绘图样本";blocked:root.busy;fire=>{root.action("samples");}}
            }
            Rectangle {background:#102432;border-radius:8px;vertical-stretch:1;min-height:210px;
                for t in root.ylabels: Text {x:3px;width:76px;height:20px;y:canvas.y + t.pos * canvas.height - 10px;text:t.label;color:#bfdae2;horizontal-alignment:right;vertical-alignment:center;font-size:12px;}
                for t in root.xlabels: Text {width:102px;height:34px;x:canvas.x + t.pos * canvas.width - 51px;y:canvas.y + canvas.height + 5px;text:t.label;color:#bfdae2;horizontal-alignment:center;vertical-alignment:center;font-size:12px;}
                canvas := Rectangle {
                    x:90px;y:20px;width:parent.width - 145px;height:parent.height - 98px;
                    Image {source:root.graph;image-fit:fill;}
                    if root.empty!="":Text {text:root.empty;color:#cee1e5;font-size:15px;horizontal-alignment:center;vertical-alignment:center;wrap:word-wrap;}
                    if root.cx>=0:Rectangle {x:parent.width * root.cx;width:1px;background:#ccf1f6bb;}
                    if root.cy>=0:Rectangle {y:parent.height * root.cy;height:1px;background:#ccf1f685;}
                    if root.anchor>=0:Rectangle {x:min(root.cx,root.anchor)*parent.width;width:abs(root.cx - root.anchor)*parent.width;background:#6dc9ed44;}
                    pointer := TouchArea {
                        mouse-cursor:crosshair;
                        property<float> px:min(1,max(0,self.mouse-x/self.width));
                        property<float> py:min(1,max(0,self.mouse-y/self.height));
                        moved=>{root.track(self.px,self.py,0);}
                        pointer-event(e)=>{
                            if e.button==PointerEventButton.left && e.kind==PointerEventKind.down {root.track(self.px,self.py,1);}
                            if e.button==PointerEventButton.left && e.kind==PointerEventKind.up {root.track(self.px,self.py,2);}
                        }
                        changed has-hover=>{if !self.has-hover && !self.pressed {root.track(0,0,3);}}
                    }
                }
                Rectangle {y:parent.height - 34px;height:34px;background:#193746;
                    HorizontalLayout {padding-left:14px;padding-right:14px;
                        Label {text:root.cursor-label;color:#f1ffff;font-size:12px;horizontal-stretch:1;}
                        Label {text:root.caption;color:#a7d9d7;font-size:12px;horizontal-alignment:right;horizontal-stretch:1;}
                    }
                }
            }
            HorizontalLayout {height:29px;spacing:10px;padding-left:9px;padding-right:20px;
                Label {text:"曲线   /   点位与注释";horizontal-stretch:1;}
                Col {text:"读数";width:110px;} Col {text:"采样时间   UTC+8";width:178px;}
                Col {text:"最小值";} Col {text:"最大值";} Col {text:"均值";} Col {text:"样本数";}
            }
            // Let the list shrink before controls below it can overflow the page.
            Rectangle {
                min-height:68px;max-height:min(188px,max(68px,root.pens.length * 49px + 4px));
                preferred-height:self.max-height;vertical-stretch:0;
                background:white;border-radius:7px;
                ListView {
                    for p[i] in root.pens: Rectangle {
                        height:49px; background:mod(i,2)==0 ? #ffffff : #f6f9fa;
                        HorizontalLayout {padding-left:9px;padding-right:20px;spacing:10px;
                            CheckBox {checked:p.active;toggled=>{root.pen-action(i,false);}}
                            Rectangle {width:23px; Rectangle {y:17px;height:15px;border-radius:3px;background:p.shade;}TouchArea {mouse-cursor:MouseCursor.pointer;clicked=>{root.pen-action(i,true);}}}
                            VerticalLayout {padding-top:4px;padding-bottom:4px;horizontal-stretch:1;
                                Label {text:p.name;font-weight:600;color:#143342;}
                                if p.note!="":Label {text:p.note;font-size:12px;color:#617783;}
                            }
                            Col {text:p.reading;width:110px;color:#00776b;font-weight:700;}
                            Col {text:p.stamp;width:178px;font-size:12px;}
                            Col {text:p.low;} Col {text:p.high;} Col {text:p.mean;} Col {text:p.count;}
                        }
                    }
                }
            }
            trend-actions := HorizontalLayout {height:42px;spacing:8px;
                Label {text:"拖动框选时间   ·   单击锁定最近绘图样本   ·   点击色块换色   ·   显示间隔留空自动保留首尾与极值";horizontal-stretch:1;font-size:12px;}
                Cmd {caption:"选择点位";blocked:root.busy;fire=>{root.tab=1;root.action("tab");}}
                Cmd {caption:"按可见曲线制表";blocked:root.busy;fire=>{root.action("use");}}
            }
          }
        }
        if root.tab==1: Rectangle {
            VerticalLayout {padding:18px;spacing:12px;
                HorizontalLayout {height:36px;spacing:9px;
                    LineEdit {enabled:!root.busy;text <=> root.filter;placeholder-text:"搜索标签名或注释";horizontal-stretch:1;edited(v)=>{root.action("filter");}}
                    ComboBox {enabled:!root.busy;model:["记录曲线","全部点位","记录事件","已选点位"];current-index <=> root.scope;selected(v)=>{root.action("filter");} width:128px;}
                    ComboBox {enabled:!root.busy;model:["按名称","按注释","按类型"];current-index <=> root.sort-idx;selected(v)=>{root.action("filter");}width:115px;}
                    Cmd {caption:root.descending ? "降序" : "升序";fire=>{root.descending=!root.descending;root.action("filter");}}
                    Cmd {caption:"选择本页";fire=>{root.action("select");}}
                    Cmd {caption:"清空";fire=>{root.action("clear");}}
                    Cmd {caption:"导入点表";fire=>{root.action("import");}}
                    Cmd {caption:"保存点表";fire=>{root.action("save-tags");}}
                }
                HorizontalLayout {height:32px;spacing:8px;
                    Label {text:root.dictionary;horizontal-stretch:1;}
                    Cmd {caption:"工程字典";fire=>{root.action("project");}}
                    Cmd {caption:"数据集点位";fire=>{root.action("dataset");}}
                    Cmd {caption:"读取运行点表";fire=>{root.action("runtime");}}
                }
                Rectangle {background:white;border-radius:8px;vertical-stretch:1;
                    VerticalLayout {padding:8px;
                        HorizontalLayout {padding-left:40px;padding-right:17px;height:35px;spacing:12px;
                            Label {text:"标签名称";horizontal-stretch:1;}
                            Label {text:"注释";horizontal-stretch:1;}
                            Label {text:"类型";width:100px;}Label {text:"曲线";width:56px;}Label {text:"事件";width:56px;}
                        }
                        ListView {
                            for t[i] in root.tags:Rectangle {
                                height:34px;background:t.active ? #dff4ee : mod(i,2)==0 ? #f4f8fa : #ffffff;
                                HorizontalLayout {padding-left:5px;padding-right:17px;spacing:12px;
                                    CheckBox {checked:t.active;width:23px;toggled=>{root.toggle(i);}}
                                    Label {text:t.name;horizontal-stretch:1;color:#142f40;}
                                    Label {text:t.note;horizontal-stretch:1;}
                                    Label {text:t.kind;width:100px;}
                                    Label {text:t.logged ? "是" : "—";width:56px;color:#087b73;}
                                    Label {text:t.evented ? "是" : "—";width:56px;}
                                }
                                TouchArea {x:35px;width:parent.width - 35px;clicked=>{root.toggle(i);}}
                            }
                        }
                    }
                }
                HorizontalLayout {height:36px;spacing:8px;
                    Label {text:root.page-count;horizontal-stretch:1;}
                    Cmd {caption:"上一页";fire=>{root.action("prev");}}
                    Cmd {caption:"下一页";fire=>{root.action("next");}}
                    Cmd {caption:"报表与数据";fire=>{root.tab=2;root.action("tab");}}
                    Cmd {caption:"查看所选趋势";primary:true;fire=>{root.action("query");}}
                }
            }
        }
        if root.tab==2:Rectangle {
            VerticalLayout {padding:16px;spacing:10px;
                HorizontalLayout {height:35px;spacing:8px;
                    Label {text:"数据集";width:65px;} LineEdit {enabled:!root.busy;text <=> root.dbfile;placeholder-text:"已有 SQLite 数据集路径";horizontal-stretch:1;}
                    Cmd {caption:"浏览…";fire=>{root.action("pick-db");}}
                    Cmd {caption:"打开数据集";fire=>{root.action("open");}}
                    Cmd {caption:"按时间生成数据集";primary:true;fire=>{root.action("create");}}
                    Cmd {caption:"导出 CSV";fire=>{root.action("csv");}}
                }
                HorizontalLayout {height:34px;spacing:8px;
                    Label {text:"单日文件";width:65px;}
                    LineEdit {enabled:!root.busy;text <=> root.single;placeholder-text:"单个 LGH 文件路径";horizontal-stretch:1;}
                    Cmd {caption:"浏览…";fire=>{root.action("pick-single");}}
                    Cmd {caption:"最新文件";fire=>{root.action("latest");}}
                    Cmd {caption:"扫描所选标签";fire=>{root.action("scan");}}
                    Cmd {caption:"查看已选趋势";primary:true;fire=>{root.action("query");}}
                }
                Label {text:root.output-note;height:34px;wrap:word-wrap;color:#087568;}
                HorizontalLayout {height:34px;spacing:8px;
                    Cmd {caption:"点位统计";primary:root.view==0;fire=>{root.action("stats");}}
                    Cmd {caption:"压缩片段";primary:root.view==1;fire=>{root.action("segments");}}
                    Cmd {caption:"绘图样本";primary:root.view==2;fire=>{root.action("samples");}}
                    Cmd {blocked:root.busy;caption:"选点";fire=>{root.tab=1;root.action("tab");}}
                    Label {text:root.data-info;horizontal-stretch:1;}
                    Cmd {caption:"上一页";fire=>{root.action("data-prev");}}
                    Cmd {caption:"下一页";fire=>{root.action("data-next");}}
                }
                Rectangle {background:white;vertical-stretch:1;border-radius:7px;
                    VerticalLayout {
                        ResultLine {background:#dfecee;head:true;mode:root.view;
                            cells:root.view==0 ? {a:"点位名称",b:"原始样本数",c:"最小值",d:"最大值",e:"均值"} :
                                  root.view==1 ? {a:"点位名称",b:"片段起始",c:"片段结束",d:"样本数",e:"数值"} :
                                                 {a:"点位名称",b:"绘图样本时间 (UTC+8)",c:"数值",d:"",e:""};
                        }
                        ListView {
                            for line[i] in root.data-lines: ResultLine {cells:line;mode:root.view;background:mod(i,2)==0 ? white : #f5f8fa;}
                        }
                    }
                }
                Label {text:"生成从历史目录读取每日 LGH。导出读取已打开的数据集，按规则网格保持前值。趋势显示间隔与导出间隔独立。";height:24px;}
            }
        }
        if root.tab==3: Rectangle {
            VerticalLayout {padding:24px;spacing:15px;
                Text {text:"工程与本机文件";color:#173743;font-weight:700;font-size:19px;height:27px;}
                Field {title:"InTouch 工程目录    /    只读复制 tagname.x";value <=> root.project;pick=>{root.action("pick-project");}}
                Field {title:"历史目录    /    每日 LGH 文件";value <=> root.history;pick=>{root.action("pick-history");}}
                Field {title:"运行点表    /    InTouch 按钮写入的 TXT 或 CSV";value <=> root.points;pick=>{root.action("pick-points");}}
                Field {title:"报表输出目录    /    SQLite 和 CSV";hint:"无法初始化默认目录时，请手动填写或浏览";value <=> root.output;pick=>{root.action("pick-output");}}
                HorizontalLayout {spacing:8px;height:36px;
                    Cmd {caption:"保存并读取工程";primary:true;blocked:root.busy;fire=>{root.action("save");}}
                    Cmd {caption:"打开已有数据集";blocked:root.busy;fire=>{root.action("pick-db");}}
                    Rectangle {horizontal-stretch:1;}
                }
                Label {text:root.dictionary;wrap:word-wrap;height:42px;}
                Label {text:"首次使用可直接打开 SQLite 示例。使用运行点表启动时，将自动读取笔名与可选的时间范围。";height:26px;}
                Rectangle {vertical-stretch:1;}
            }
        }
        if root.tab==4:Rectangle {
            VerticalLayout {padding:42px;spacing:18px;
                Text {text:"LGH 历史趋势与报表    /    0.5.3";color:#153945;font-size:25px;font-weight:700;height:40px;}
                Label {text:"Windows 桌面版    ·    Rust  /  Slint  /  tiny-skia  /  SQLite";height:26px;}
                Label {text:"本机历史查询，时间按 UTC+8 显示。均值按实际样本数计算。图中仅显示各时间段的首尾及极值。";height:24px;}
                // Keep the fixed-size attribution from limiting the whole page width.
                HorizontalLayout { height:144px;
                    AboutSlint {width:290px;}
                    Rectangle {horizontal-stretch:1;}
                }
                Rectangle {vertical-stretch:1;}
            }
        }
        status-bar := Rectangle {height:43px;background:#dee9ed;
            HorizontalLayout {padding-left:17px;padding-right:16px;spacing:12px;
                Label {text:root.status;color:#1c4858;wrap:word-wrap;horizontal-stretch:1;}
                if root.running:Cmd {caption:"停止查询";fire=>{root.action("stop");}}
                Label {text:"本机运行    /    v0.5.3";color:#587381;width:160px;horizontal-alignment:right;}
            }
        }
    }
}
}
