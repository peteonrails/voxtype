_voxtype() {
    local i cur prev opts cmd
    COMPREPLY=()
    if [[ "${BASH_VERSINFO[0]}" -ge 4 ]]; then
        cur="$2"
    else
        cur="${COMP_WORDS[COMP_CWORD]}"
    fi
    prev="$3"
    cmd=""
    opts=""

    for i in "${COMP_WORDS[@]:0:COMP_CWORD}"
    do
        case "${cmd},${i}" in
            ",$1")
                cmd="voxtype"
                ;;
            voxtype,advise)
                cmd="voxtype__subcmd__advise"
                ;;
            voxtype,check-update)
                cmd="voxtype__subcmd__check__subcmd__update"
                ;;
            voxtype,cloud)
                cmd="voxtype__subcmd__cloud"
                ;;
            voxtype,config)
                cmd="voxtype__subcmd__config"
                ;;
            voxtype,configure)
                cmd="voxtype__subcmd__configure"
                ;;
            voxtype,daemon)
                cmd="voxtype__subcmd__daemon"
                ;;
            voxtype,dictate)
                cmd="voxtype__subcmd__dictate"
                ;;
            voxtype,doctor)
                cmd="voxtype__subcmd__doctor"
                ;;
            voxtype,help)
                cmd="voxtype__subcmd__help"
                ;;
            voxtype,history)
                cmd="voxtype__subcmd__history"
                ;;
            voxtype,info)
                cmd="voxtype__subcmd__info"
                ;;
            voxtype,keys)
                cmd="voxtype__subcmd__keys"
                ;;
            voxtype,learn)
                cmd="voxtype__subcmd__learn"
                ;;
            voxtype,meeting)
                cmd="voxtype__subcmd__meeting"
                ;;
            voxtype,osd)
                cmd="voxtype__subcmd__osd"
                ;;
            voxtype,paste-last)
                cmd="voxtype__subcmd__paste__subcmd__last"
                ;;
            voxtype,record)
                cmd="voxtype__subcmd__record"
                ;;
            voxtype,settings)
                cmd="voxtype__subcmd__settings"
                ;;
            voxtype,setup)
                cmd="voxtype__subcmd__setup"
                ;;
            voxtype,stats)
                cmd="voxtype__subcmd__stats"
                ;;
            voxtype,status)
                cmd="voxtype__subcmd__status"
                ;;
            voxtype,transcribe)
                cmd="voxtype__subcmd__transcribe"
                ;;
            voxtype,transcribe-worker)
                cmd="voxtype__subcmd__transcribe__subcmd__worker"
                ;;
            voxtype__subcmd__advise,apply)
                cmd="voxtype__subcmd__advise__subcmd__apply"
                ;;
            voxtype__subcmd__advise,benchmark)
                cmd="voxtype__subcmd__advise__subcmd__benchmark"
                ;;
            voxtype__subcmd__advise,dismiss)
                cmd="voxtype__subcmd__advise__subcmd__dismiss"
                ;;
            voxtype__subcmd__advise,help)
                cmd="voxtype__subcmd__advise__subcmd__help"
                ;;
            voxtype__subcmd__advise,review)
                cmd="voxtype__subcmd__advise__subcmd__review"
                ;;
            voxtype__subcmd__advise,undo)
                cmd="voxtype__subcmd__advise__subcmd__undo"
                ;;
            voxtype__subcmd__advise__subcmd__help,apply)
                cmd="voxtype__subcmd__advise__subcmd__help__subcmd__apply"
                ;;
            voxtype__subcmd__advise__subcmd__help,benchmark)
                cmd="voxtype__subcmd__advise__subcmd__help__subcmd__benchmark"
                ;;
            voxtype__subcmd__advise__subcmd__help,dismiss)
                cmd="voxtype__subcmd__advise__subcmd__help__subcmd__dismiss"
                ;;
            voxtype__subcmd__advise__subcmd__help,help)
                cmd="voxtype__subcmd__advise__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__advise__subcmd__help,review)
                cmd="voxtype__subcmd__advise__subcmd__help__subcmd__review"
                ;;
            voxtype__subcmd__advise__subcmd__help,undo)
                cmd="voxtype__subcmd__advise__subcmd__help__subcmd__undo"
                ;;
            voxtype__subcmd__cloud,device-id)
                cmd="voxtype__subcmd__cloud__subcmd__device__subcmd__id"
                ;;
            voxtype__subcmd__cloud,help)
                cmd="voxtype__subcmd__cloud__subcmd__help"
                ;;
            voxtype__subcmd__cloud,plans)
                cmd="voxtype__subcmd__cloud__subcmd__plans"
                ;;
            voxtype__subcmd__cloud,status)
                cmd="voxtype__subcmd__cloud__subcmd__status"
                ;;
            voxtype__subcmd__cloud,trial)
                cmd="voxtype__subcmd__cloud__subcmd__trial"
                ;;
            voxtype__subcmd__cloud__subcmd__help,device-id)
                cmd="voxtype__subcmd__cloud__subcmd__help__subcmd__device__subcmd__id"
                ;;
            voxtype__subcmd__cloud__subcmd__help,help)
                cmd="voxtype__subcmd__cloud__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__cloud__subcmd__help,plans)
                cmd="voxtype__subcmd__cloud__subcmd__help__subcmd__plans"
                ;;
            voxtype__subcmd__cloud__subcmd__help,status)
                cmd="voxtype__subcmd__cloud__subcmd__help__subcmd__status"
                ;;
            voxtype__subcmd__cloud__subcmd__help,trial)
                cmd="voxtype__subcmd__cloud__subcmd__help__subcmd__trial"
                ;;
            voxtype__subcmd__config,get)
                cmd="voxtype__subcmd__config__subcmd__get"
                ;;
            voxtype__subcmd__config,help)
                cmd="voxtype__subcmd__config__subcmd__help"
                ;;
            voxtype__subcmd__config,rename-profile)
                cmd="voxtype__subcmd__config__subcmd__rename__subcmd__profile"
                ;;
            voxtype__subcmd__config,schema)
                cmd="voxtype__subcmd__config__subcmd__schema"
                ;;
            voxtype__subcmd__config,select-model)
                cmd="voxtype__subcmd__config__subcmd__select__subcmd__model"
                ;;
            voxtype__subcmd__config,set)
                cmd="voxtype__subcmd__config__subcmd__set"
                ;;
            voxtype__subcmd__config,unset)
                cmd="voxtype__subcmd__config__subcmd__unset"
                ;;
            voxtype__subcmd__config,validate-selection)
                cmd="voxtype__subcmd__config__subcmd__validate__subcmd__selection"
                ;;
            voxtype__subcmd__config__subcmd__help,get)
                cmd="voxtype__subcmd__config__subcmd__help__subcmd__get"
                ;;
            voxtype__subcmd__config__subcmd__help,help)
                cmd="voxtype__subcmd__config__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__config__subcmd__help,rename-profile)
                cmd="voxtype__subcmd__config__subcmd__help__subcmd__rename__subcmd__profile"
                ;;
            voxtype__subcmd__config__subcmd__help,schema)
                cmd="voxtype__subcmd__config__subcmd__help__subcmd__schema"
                ;;
            voxtype__subcmd__config__subcmd__help,select-model)
                cmd="voxtype__subcmd__config__subcmd__help__subcmd__select__subcmd__model"
                ;;
            voxtype__subcmd__config__subcmd__help,set)
                cmd="voxtype__subcmd__config__subcmd__help__subcmd__set"
                ;;
            voxtype__subcmd__config__subcmd__help,unset)
                cmd="voxtype__subcmd__config__subcmd__help__subcmd__unset"
                ;;
            voxtype__subcmd__config__subcmd__help,validate-selection)
                cmd="voxtype__subcmd__config__subcmd__help__subcmd__validate__subcmd__selection"
                ;;
            voxtype__subcmd__dictate,cancel)
                cmd="voxtype__subcmd__dictate__subcmd__cancel"
                ;;
            voxtype__subcmd__dictate,help)
                cmd="voxtype__subcmd__dictate__subcmd__help"
                ;;
            voxtype__subcmd__dictate,start)
                cmd="voxtype__subcmd__dictate__subcmd__start"
                ;;
            voxtype__subcmd__dictate,status)
                cmd="voxtype__subcmd__dictate__subcmd__status"
                ;;
            voxtype__subcmd__dictate,stop)
                cmd="voxtype__subcmd__dictate__subcmd__stop"
                ;;
            voxtype__subcmd__dictate,toggle)
                cmd="voxtype__subcmd__dictate__subcmd__toggle"
                ;;
            voxtype__subcmd__dictate__subcmd__help,cancel)
                cmd="voxtype__subcmd__dictate__subcmd__help__subcmd__cancel"
                ;;
            voxtype__subcmd__dictate__subcmd__help,help)
                cmd="voxtype__subcmd__dictate__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__dictate__subcmd__help,start)
                cmd="voxtype__subcmd__dictate__subcmd__help__subcmd__start"
                ;;
            voxtype__subcmd__dictate__subcmd__help,status)
                cmd="voxtype__subcmd__dictate__subcmd__help__subcmd__status"
                ;;
            voxtype__subcmd__dictate__subcmd__help,stop)
                cmd="voxtype__subcmd__dictate__subcmd__help__subcmd__stop"
                ;;
            voxtype__subcmd__dictate__subcmd__help,toggle)
                cmd="voxtype__subcmd__dictate__subcmd__help__subcmd__toggle"
                ;;
            voxtype__subcmd__help,advise)
                cmd="voxtype__subcmd__help__subcmd__advise"
                ;;
            voxtype__subcmd__help,check-update)
                cmd="voxtype__subcmd__help__subcmd__check__subcmd__update"
                ;;
            voxtype__subcmd__help,cloud)
                cmd="voxtype__subcmd__help__subcmd__cloud"
                ;;
            voxtype__subcmd__help,config)
                cmd="voxtype__subcmd__help__subcmd__config"
                ;;
            voxtype__subcmd__help,configure)
                cmd="voxtype__subcmd__help__subcmd__configure"
                ;;
            voxtype__subcmd__help,daemon)
                cmd="voxtype__subcmd__help__subcmd__daemon"
                ;;
            voxtype__subcmd__help,dictate)
                cmd="voxtype__subcmd__help__subcmd__dictate"
                ;;
            voxtype__subcmd__help,doctor)
                cmd="voxtype__subcmd__help__subcmd__doctor"
                ;;
            voxtype__subcmd__help,help)
                cmd="voxtype__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__help,history)
                cmd="voxtype__subcmd__help__subcmd__history"
                ;;
            voxtype__subcmd__help,info)
                cmd="voxtype__subcmd__help__subcmd__info"
                ;;
            voxtype__subcmd__help,keys)
                cmd="voxtype__subcmd__help__subcmd__keys"
                ;;
            voxtype__subcmd__help,learn)
                cmd="voxtype__subcmd__help__subcmd__learn"
                ;;
            voxtype__subcmd__help,meeting)
                cmd="voxtype__subcmd__help__subcmd__meeting"
                ;;
            voxtype__subcmd__help,osd)
                cmd="voxtype__subcmd__help__subcmd__osd"
                ;;
            voxtype__subcmd__help,paste-last)
                cmd="voxtype__subcmd__help__subcmd__paste__subcmd__last"
                ;;
            voxtype__subcmd__help,record)
                cmd="voxtype__subcmd__help__subcmd__record"
                ;;
            voxtype__subcmd__help,settings)
                cmd="voxtype__subcmd__help__subcmd__settings"
                ;;
            voxtype__subcmd__help,setup)
                cmd="voxtype__subcmd__help__subcmd__setup"
                ;;
            voxtype__subcmd__help,stats)
                cmd="voxtype__subcmd__help__subcmd__stats"
                ;;
            voxtype__subcmd__help,status)
                cmd="voxtype__subcmd__help__subcmd__status"
                ;;
            voxtype__subcmd__help,transcribe)
                cmd="voxtype__subcmd__help__subcmd__transcribe"
                ;;
            voxtype__subcmd__help,transcribe-worker)
                cmd="voxtype__subcmd__help__subcmd__transcribe__subcmd__worker"
                ;;
            voxtype__subcmd__help__subcmd__advise,apply)
                cmd="voxtype__subcmd__help__subcmd__advise__subcmd__apply"
                ;;
            voxtype__subcmd__help__subcmd__advise,benchmark)
                cmd="voxtype__subcmd__help__subcmd__advise__subcmd__benchmark"
                ;;
            voxtype__subcmd__help__subcmd__advise,dismiss)
                cmd="voxtype__subcmd__help__subcmd__advise__subcmd__dismiss"
                ;;
            voxtype__subcmd__help__subcmd__advise,review)
                cmd="voxtype__subcmd__help__subcmd__advise__subcmd__review"
                ;;
            voxtype__subcmd__help__subcmd__advise,undo)
                cmd="voxtype__subcmd__help__subcmd__advise__subcmd__undo"
                ;;
            voxtype__subcmd__help__subcmd__cloud,device-id)
                cmd="voxtype__subcmd__help__subcmd__cloud__subcmd__device__subcmd__id"
                ;;
            voxtype__subcmd__help__subcmd__cloud,plans)
                cmd="voxtype__subcmd__help__subcmd__cloud__subcmd__plans"
                ;;
            voxtype__subcmd__help__subcmd__cloud,status)
                cmd="voxtype__subcmd__help__subcmd__cloud__subcmd__status"
                ;;
            voxtype__subcmd__help__subcmd__cloud,trial)
                cmd="voxtype__subcmd__help__subcmd__cloud__subcmd__trial"
                ;;
            voxtype__subcmd__help__subcmd__config,get)
                cmd="voxtype__subcmd__help__subcmd__config__subcmd__get"
                ;;
            voxtype__subcmd__help__subcmd__config,rename-profile)
                cmd="voxtype__subcmd__help__subcmd__config__subcmd__rename__subcmd__profile"
                ;;
            voxtype__subcmd__help__subcmd__config,schema)
                cmd="voxtype__subcmd__help__subcmd__config__subcmd__schema"
                ;;
            voxtype__subcmd__help__subcmd__config,select-model)
                cmd="voxtype__subcmd__help__subcmd__config__subcmd__select__subcmd__model"
                ;;
            voxtype__subcmd__help__subcmd__config,set)
                cmd="voxtype__subcmd__help__subcmd__config__subcmd__set"
                ;;
            voxtype__subcmd__help__subcmd__config,unset)
                cmd="voxtype__subcmd__help__subcmd__config__subcmd__unset"
                ;;
            voxtype__subcmd__help__subcmd__config,validate-selection)
                cmd="voxtype__subcmd__help__subcmd__config__subcmd__validate__subcmd__selection"
                ;;
            voxtype__subcmd__help__subcmd__dictate,cancel)
                cmd="voxtype__subcmd__help__subcmd__dictate__subcmd__cancel"
                ;;
            voxtype__subcmd__help__subcmd__dictate,start)
                cmd="voxtype__subcmd__help__subcmd__dictate__subcmd__start"
                ;;
            voxtype__subcmd__help__subcmd__dictate,status)
                cmd="voxtype__subcmd__help__subcmd__dictate__subcmd__status"
                ;;
            voxtype__subcmd__help__subcmd__dictate,stop)
                cmd="voxtype__subcmd__help__subcmd__dictate__subcmd__stop"
                ;;
            voxtype__subcmd__help__subcmd__dictate,toggle)
                cmd="voxtype__subcmd__help__subcmd__dictate__subcmd__toggle"
                ;;
            voxtype__subcmd__help__subcmd__history,clear)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__clear"
                ;;
            voxtype__subcmd__help__subcmd__history,copy)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__copy"
                ;;
            voxtype__subcmd__help__subcmd__history,correct)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__correct"
                ;;
            voxtype__subcmd__help__subcmd__history,delete)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__delete"
                ;;
            voxtype__subcmd__help__subcmd__history,disable)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__disable"
                ;;
            voxtype__subcmd__help__subcmd__history,enable)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__enable"
                ;;
            voxtype__subcmd__help__subcmd__history,list)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__list"
                ;;
            voxtype__subcmd__help__subcmd__history,paste)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__paste"
                ;;
            voxtype__subcmd__help__subcmd__history,pause)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__pause"
                ;;
            voxtype__subcmd__help__subcmd__history,reindex)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__reindex"
                ;;
            voxtype__subcmd__help__subcmd__history,resume)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__resume"
                ;;
            voxtype__subcmd__help__subcmd__history,retention)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__retention"
                ;;
            voxtype__subcmd__help__subcmd__history,rule)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__rule"
                ;;
            voxtype__subcmd__help__subcmd__history,search)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__search"
                ;;
            voxtype__subcmd__help__subcmd__history,show)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__show"
                ;;
            voxtype__subcmd__help__subcmd__history,status)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__status"
                ;;
            voxtype__subcmd__help__subcmd__history,view)
                cmd="voxtype__subcmd__help__subcmd__history__subcmd__view"
                ;;
            voxtype__subcmd__help__subcmd__info,accel)
                cmd="voxtype__subcmd__help__subcmd__info__subcmd__accel"
                ;;
            voxtype__subcmd__help__subcmd__info,devices)
                cmd="voxtype__subcmd__help__subcmd__info__subcmd__devices"
                ;;
            voxtype__subcmd__help__subcmd__info,engines)
                cmd="voxtype__subcmd__help__subcmd__info__subcmd__engines"
                ;;
            voxtype__subcmd__help__subcmd__info,models)
                cmd="voxtype__subcmd__help__subcmd__info__subcmd__models"
                ;;
            voxtype__subcmd__help__subcmd__info,presets)
                cmd="voxtype__subcmd__help__subcmd__info__subcmd__presets"
                ;;
            voxtype__subcmd__help__subcmd__info,recommend)
                cmd="voxtype__subcmd__help__subcmd__info__subcmd__recommend"
                ;;
            voxtype__subcmd__help__subcmd__info,styles)
                cmd="voxtype__subcmd__help__subcmd__info__subcmd__styles"
                ;;
            voxtype__subcmd__help__subcmd__info,variants)
                cmd="voxtype__subcmd__help__subcmd__info__subcmd__variants"
                ;;
            voxtype__subcmd__help__subcmd__keys,check)
                cmd="voxtype__subcmd__help__subcmd__keys__subcmd__check"
                ;;
            voxtype__subcmd__help__subcmd__keys,remove)
                cmd="voxtype__subcmd__help__subcmd__keys__subcmd__remove"
                ;;
            voxtype__subcmd__help__subcmd__keys,set)
                cmd="voxtype__subcmd__help__subcmd__keys__subcmd__set"
                ;;
            voxtype__subcmd__help__subcmd__keys,status)
                cmd="voxtype__subcmd__help__subcmd__keys__subcmd__status"
                ;;
            voxtype__subcmd__help__subcmd__meeting,actions)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__actions"
                ;;
            voxtype__subcmd__help__subcmd__meeting,annotate)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__annotate"
                ;;
            voxtype__subcmd__help__subcmd__meeting,announcement)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__announcement"
                ;;
            voxtype__subcmd__help__subcmd__meeting,ask)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__ask"
                ;;
            voxtype__subcmd__help__subcmd__meeting,assistant)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__assistant"
                ;;
            voxtype__subcmd__help__subcmd__meeting,calendar)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__calendar"
                ;;
            voxtype__subcmd__help__subcmd__meeting,delete)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__delete"
                ;;
            voxtype__subcmd__help__subcmd__meeting,delete-line)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__delete__subcmd__line"
                ;;
            voxtype__subcmd__help__subcmd__meeting,edit)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__edit"
                ;;
            voxtype__subcmd__help__subcmd__meeting,export)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__export"
                ;;
            voxtype__subcmd__help__subcmd__meeting,import)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__import"
                ;;
            voxtype__subcmd__help__subcmd__meeting,label)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__label"
                ;;
            voxtype__subcmd__help__subcmd__meeting,list)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__list"
                ;;
            voxtype__subcmd__help__subcmd__meeting,my-name)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__my__subcmd__name"
                ;;
            voxtype__subcmd__help__subcmd__meeting,notes)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__notes"
                ;;
            voxtype__subcmd__help__subcmd__meeting,notice)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__notice"
                ;;
            voxtype__subcmd__help__subcmd__meeting,pause)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__pause"
                ;;
            voxtype__subcmd__help__subcmd__meeting,play)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__play"
                ;;
            voxtype__subcmd__help__subcmd__meeting,reassign)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__reassign"
                ;;
            voxtype__subcmd__help__subcmd__meeting,recover)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__recover"
                ;;
            voxtype__subcmd__help__subcmd__meeting,resume)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__resume"
                ;;
            voxtype__subcmd__help__subcmd__meeting,retranscribe)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__retranscribe"
                ;;
            voxtype__subcmd__help__subcmd__meeting,search)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__search"
                ;;
            voxtype__subcmd__help__subcmd__meeting,share)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__share"
                ;;
            voxtype__subcmd__help__subcmd__meeting,show)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__show"
                ;;
            voxtype__subcmd__help__subcmd__meeting,soundcheck)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__soundcheck"
                ;;
            voxtype__subcmd__help__subcmd__meeting,speaker-host)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__speaker__subcmd__host"
                ;;
            voxtype__subcmd__help__subcmd__meeting,start)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__start"
                ;;
            voxtype__subcmd__help__subcmd__meeting,status)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__status"
                ;;
            voxtype__subcmd__help__subcmd__meeting,stop)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__stop"
                ;;
            voxtype__subcmd__help__subcmd__meeting,suggest)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__suggest"
                ;;
            voxtype__subcmd__help__subcmd__meeting,summarize)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__summarize"
                ;;
            voxtype__subcmd__help__subcmd__meeting,title)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__title"
                ;;
            voxtype__subcmd__help__subcmd__meeting,todoist)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__todoist"
                ;;
            voxtype__subcmd__help__subcmd__meeting,view)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__view"
                ;;
            voxtype__subcmd__help__subcmd__meeting,watch)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__watch"
                ;;
            voxtype__subcmd__help__subcmd__meeting,waveform)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__waveform"
                ;;
            voxtype__subcmd__help__subcmd__meeting__subcmd__assistant,allow)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__allow"
                ;;
            voxtype__subcmd__help__subcmd__meeting__subcmd__assistant,revoke)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__revoke"
                ;;
            voxtype__subcmd__help__subcmd__meeting__subcmd__assistant,status)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__status"
                ;;
            voxtype__subcmd__help__subcmd__meeting__subcmd__calendar,clear)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__clear"
                ;;
            voxtype__subcmd__help__subcmd__meeting__subcmd__calendar,set-ics)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__set__subcmd__ics"
                ;;
            voxtype__subcmd__help__subcmd__meeting__subcmd__calendar,status)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__status"
                ;;
            voxtype__subcmd__help__subcmd__meeting__subcmd__todoist,connect)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__connect"
                ;;
            voxtype__subcmd__help__subcmd__meeting__subcmd__todoist,disconnect)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__disconnect"
                ;;
            voxtype__subcmd__help__subcmd__meeting__subcmd__todoist,status)
                cmd="voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__status"
                ;;
            voxtype__subcmd__help__subcmd__osd,preview)
                cmd="voxtype__subcmd__help__subcmd__osd__subcmd__preview"
                ;;
            voxtype__subcmd__help__subcmd__record,cancel)
                cmd="voxtype__subcmd__help__subcmd__record__subcmd__cancel"
                ;;
            voxtype__subcmd__help__subcmd__record,start)
                cmd="voxtype__subcmd__help__subcmd__record__subcmd__start"
                ;;
            voxtype__subcmd__help__subcmd__record,stop)
                cmd="voxtype__subcmd__help__subcmd__record__subcmd__stop"
                ;;
            voxtype__subcmd__help__subcmd__record,toggle)
                cmd="voxtype__subcmd__help__subcmd__record__subcmd__toggle"
                ;;
            voxtype__subcmd__help__subcmd__setup,browser-extension)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__browser__subcmd__extension"
                ;;
            voxtype__subcmd__help__subcmd__setup,calibrate)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__calibrate"
                ;;
            voxtype__subcmd__help__subcmd__setup,check)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__check"
                ;;
            voxtype__subcmd__help__subcmd__setup,compositor)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__compositor"
                ;;
            voxtype__subcmd__help__subcmd__setup,dms)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__dms"
                ;;
            voxtype__subcmd__help__subcmd__setup,first-run)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__first__subcmd__run"
                ;;
            voxtype__subcmd__help__subcmd__setup,gpu)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__gpu"
                ;;
            voxtype__subcmd__help__subcmd__setup,icons)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__icons"
                ;;
            voxtype__subcmd__help__subcmd__setup,lard)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__lard"
                ;;
            voxtype__subcmd__help__subcmd__setup,migrate)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__migrate"
                ;;
            voxtype__subcmd__help__subcmd__setup,model)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__model"
                ;;
            voxtype__subcmd__help__subcmd__setup,npu)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__npu"
                ;;
            voxtype__subcmd__help__subcmd__setup,omarchy)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__omarchy"
                ;;
            voxtype__subcmd__help__subcmd__setup,onnx)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__onnx"
                ;;
            voxtype__subcmd__help__subcmd__setup,osd)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__osd"
                ;;
            voxtype__subcmd__help__subcmd__setup,parakeet)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__parakeet"
                ;;
            voxtype__subcmd__help__subcmd__setup,punctuation)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__punctuation"
                ;;
            voxtype__subcmd__help__subcmd__setup,quickshell)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__quickshell"
                ;;
            voxtype__subcmd__help__subcmd__setup,remote)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__remote"
                ;;
            voxtype__subcmd__help__subcmd__setup,skill)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__skill"
                ;;
            voxtype__subcmd__help__subcmd__setup,systemd)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__systemd"
                ;;
            voxtype__subcmd__help__subcmd__setup,vad)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__vad"
                ;;
            voxtype__subcmd__help__subcmd__setup,variant)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__variant"
                ;;
            voxtype__subcmd__help__subcmd__setup,waybar)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__waybar"
                ;;
            voxtype__subcmd__help__subcmd__setup__subcmd__compositor,hyprland)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__hyprland"
                ;;
            voxtype__subcmd__help__subcmd__setup__subcmd__compositor,river)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__river"
                ;;
            voxtype__subcmd__help__subcmd__setup__subcmd__compositor,sway)
                cmd="voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__sway"
                ;;
            voxtype__subcmd__history,clear)
                cmd="voxtype__subcmd__history__subcmd__clear"
                ;;
            voxtype__subcmd__history,copy)
                cmd="voxtype__subcmd__history__subcmd__copy"
                ;;
            voxtype__subcmd__history,correct)
                cmd="voxtype__subcmd__history__subcmd__correct"
                ;;
            voxtype__subcmd__history,delete)
                cmd="voxtype__subcmd__history__subcmd__delete"
                ;;
            voxtype__subcmd__history,disable)
                cmd="voxtype__subcmd__history__subcmd__disable"
                ;;
            voxtype__subcmd__history,enable)
                cmd="voxtype__subcmd__history__subcmd__enable"
                ;;
            voxtype__subcmd__history,help)
                cmd="voxtype__subcmd__history__subcmd__help"
                ;;
            voxtype__subcmd__history,list)
                cmd="voxtype__subcmd__history__subcmd__list"
                ;;
            voxtype__subcmd__history,paste)
                cmd="voxtype__subcmd__history__subcmd__paste"
                ;;
            voxtype__subcmd__history,pause)
                cmd="voxtype__subcmd__history__subcmd__pause"
                ;;
            voxtype__subcmd__history,reindex)
                cmd="voxtype__subcmd__history__subcmd__reindex"
                ;;
            voxtype__subcmd__history,resume)
                cmd="voxtype__subcmd__history__subcmd__resume"
                ;;
            voxtype__subcmd__history,retention)
                cmd="voxtype__subcmd__history__subcmd__retention"
                ;;
            voxtype__subcmd__history,rule)
                cmd="voxtype__subcmd__history__subcmd__rule"
                ;;
            voxtype__subcmd__history,search)
                cmd="voxtype__subcmd__history__subcmd__search"
                ;;
            voxtype__subcmd__history,show)
                cmd="voxtype__subcmd__history__subcmd__show"
                ;;
            voxtype__subcmd__history,status)
                cmd="voxtype__subcmd__history__subcmd__status"
                ;;
            voxtype__subcmd__history,view)
                cmd="voxtype__subcmd__history__subcmd__view"
                ;;
            voxtype__subcmd__history__subcmd__help,clear)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__clear"
                ;;
            voxtype__subcmd__history__subcmd__help,copy)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__copy"
                ;;
            voxtype__subcmd__history__subcmd__help,correct)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__correct"
                ;;
            voxtype__subcmd__history__subcmd__help,delete)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__delete"
                ;;
            voxtype__subcmd__history__subcmd__help,disable)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__disable"
                ;;
            voxtype__subcmd__history__subcmd__help,enable)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__enable"
                ;;
            voxtype__subcmd__history__subcmd__help,help)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__history__subcmd__help,list)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__list"
                ;;
            voxtype__subcmd__history__subcmd__help,paste)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__paste"
                ;;
            voxtype__subcmd__history__subcmd__help,pause)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__pause"
                ;;
            voxtype__subcmd__history__subcmd__help,reindex)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__reindex"
                ;;
            voxtype__subcmd__history__subcmd__help,resume)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__resume"
                ;;
            voxtype__subcmd__history__subcmd__help,retention)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__retention"
                ;;
            voxtype__subcmd__history__subcmd__help,rule)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__rule"
                ;;
            voxtype__subcmd__history__subcmd__help,search)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__search"
                ;;
            voxtype__subcmd__history__subcmd__help,show)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__show"
                ;;
            voxtype__subcmd__history__subcmd__help,status)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__status"
                ;;
            voxtype__subcmd__history__subcmd__help,view)
                cmd="voxtype__subcmd__history__subcmd__help__subcmd__view"
                ;;
            voxtype__subcmd__info,accel)
                cmd="voxtype__subcmd__info__subcmd__accel"
                ;;
            voxtype__subcmd__info,devices)
                cmd="voxtype__subcmd__info__subcmd__devices"
                ;;
            voxtype__subcmd__info,engines)
                cmd="voxtype__subcmd__info__subcmd__engines"
                ;;
            voxtype__subcmd__info,help)
                cmd="voxtype__subcmd__info__subcmd__help"
                ;;
            voxtype__subcmd__info,models)
                cmd="voxtype__subcmd__info__subcmd__models"
                ;;
            voxtype__subcmd__info,presets)
                cmd="voxtype__subcmd__info__subcmd__presets"
                ;;
            voxtype__subcmd__info,recommend)
                cmd="voxtype__subcmd__info__subcmd__recommend"
                ;;
            voxtype__subcmd__info,styles)
                cmd="voxtype__subcmd__info__subcmd__styles"
                ;;
            voxtype__subcmd__info,variants)
                cmd="voxtype__subcmd__info__subcmd__variants"
                ;;
            voxtype__subcmd__info__subcmd__help,accel)
                cmd="voxtype__subcmd__info__subcmd__help__subcmd__accel"
                ;;
            voxtype__subcmd__info__subcmd__help,devices)
                cmd="voxtype__subcmd__info__subcmd__help__subcmd__devices"
                ;;
            voxtype__subcmd__info__subcmd__help,engines)
                cmd="voxtype__subcmd__info__subcmd__help__subcmd__engines"
                ;;
            voxtype__subcmd__info__subcmd__help,help)
                cmd="voxtype__subcmd__info__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__info__subcmd__help,models)
                cmd="voxtype__subcmd__info__subcmd__help__subcmd__models"
                ;;
            voxtype__subcmd__info__subcmd__help,presets)
                cmd="voxtype__subcmd__info__subcmd__help__subcmd__presets"
                ;;
            voxtype__subcmd__info__subcmd__help,recommend)
                cmd="voxtype__subcmd__info__subcmd__help__subcmd__recommend"
                ;;
            voxtype__subcmd__info__subcmd__help,styles)
                cmd="voxtype__subcmd__info__subcmd__help__subcmd__styles"
                ;;
            voxtype__subcmd__info__subcmd__help,variants)
                cmd="voxtype__subcmd__info__subcmd__help__subcmd__variants"
                ;;
            voxtype__subcmd__keys,check)
                cmd="voxtype__subcmd__keys__subcmd__check"
                ;;
            voxtype__subcmd__keys,help)
                cmd="voxtype__subcmd__keys__subcmd__help"
                ;;
            voxtype__subcmd__keys,remove)
                cmd="voxtype__subcmd__keys__subcmd__remove"
                ;;
            voxtype__subcmd__keys,set)
                cmd="voxtype__subcmd__keys__subcmd__set"
                ;;
            voxtype__subcmd__keys,status)
                cmd="voxtype__subcmd__keys__subcmd__status"
                ;;
            voxtype__subcmd__keys__subcmd__help,check)
                cmd="voxtype__subcmd__keys__subcmd__help__subcmd__check"
                ;;
            voxtype__subcmd__keys__subcmd__help,help)
                cmd="voxtype__subcmd__keys__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__keys__subcmd__help,remove)
                cmd="voxtype__subcmd__keys__subcmd__help__subcmd__remove"
                ;;
            voxtype__subcmd__keys__subcmd__help,set)
                cmd="voxtype__subcmd__keys__subcmd__help__subcmd__set"
                ;;
            voxtype__subcmd__keys__subcmd__help,status)
                cmd="voxtype__subcmd__keys__subcmd__help__subcmd__status"
                ;;
            voxtype__subcmd__meeting,actions)
                cmd="voxtype__subcmd__meeting__subcmd__actions"
                ;;
            voxtype__subcmd__meeting,annotate)
                cmd="voxtype__subcmd__meeting__subcmd__annotate"
                ;;
            voxtype__subcmd__meeting,announcement)
                cmd="voxtype__subcmd__meeting__subcmd__announcement"
                ;;
            voxtype__subcmd__meeting,ask)
                cmd="voxtype__subcmd__meeting__subcmd__ask"
                ;;
            voxtype__subcmd__meeting,assistant)
                cmd="voxtype__subcmd__meeting__subcmd__assistant"
                ;;
            voxtype__subcmd__meeting,calendar)
                cmd="voxtype__subcmd__meeting__subcmd__calendar"
                ;;
            voxtype__subcmd__meeting,delete)
                cmd="voxtype__subcmd__meeting__subcmd__delete"
                ;;
            voxtype__subcmd__meeting,delete-line)
                cmd="voxtype__subcmd__meeting__subcmd__delete__subcmd__line"
                ;;
            voxtype__subcmd__meeting,edit)
                cmd="voxtype__subcmd__meeting__subcmd__edit"
                ;;
            voxtype__subcmd__meeting,export)
                cmd="voxtype__subcmd__meeting__subcmd__export"
                ;;
            voxtype__subcmd__meeting,help)
                cmd="voxtype__subcmd__meeting__subcmd__help"
                ;;
            voxtype__subcmd__meeting,import)
                cmd="voxtype__subcmd__meeting__subcmd__import"
                ;;
            voxtype__subcmd__meeting,label)
                cmd="voxtype__subcmd__meeting__subcmd__label"
                ;;
            voxtype__subcmd__meeting,list)
                cmd="voxtype__subcmd__meeting__subcmd__list"
                ;;
            voxtype__subcmd__meeting,my-name)
                cmd="voxtype__subcmd__meeting__subcmd__my__subcmd__name"
                ;;
            voxtype__subcmd__meeting,notes)
                cmd="voxtype__subcmd__meeting__subcmd__notes"
                ;;
            voxtype__subcmd__meeting,notice)
                cmd="voxtype__subcmd__meeting__subcmd__notice"
                ;;
            voxtype__subcmd__meeting,pause)
                cmd="voxtype__subcmd__meeting__subcmd__pause"
                ;;
            voxtype__subcmd__meeting,play)
                cmd="voxtype__subcmd__meeting__subcmd__play"
                ;;
            voxtype__subcmd__meeting,reassign)
                cmd="voxtype__subcmd__meeting__subcmd__reassign"
                ;;
            voxtype__subcmd__meeting,recover)
                cmd="voxtype__subcmd__meeting__subcmd__recover"
                ;;
            voxtype__subcmd__meeting,resume)
                cmd="voxtype__subcmd__meeting__subcmd__resume"
                ;;
            voxtype__subcmd__meeting,retranscribe)
                cmd="voxtype__subcmd__meeting__subcmd__retranscribe"
                ;;
            voxtype__subcmd__meeting,search)
                cmd="voxtype__subcmd__meeting__subcmd__search"
                ;;
            voxtype__subcmd__meeting,share)
                cmd="voxtype__subcmd__meeting__subcmd__share"
                ;;
            voxtype__subcmd__meeting,show)
                cmd="voxtype__subcmd__meeting__subcmd__show"
                ;;
            voxtype__subcmd__meeting,soundcheck)
                cmd="voxtype__subcmd__meeting__subcmd__soundcheck"
                ;;
            voxtype__subcmd__meeting,speaker-host)
                cmd="voxtype__subcmd__meeting__subcmd__speaker__subcmd__host"
                ;;
            voxtype__subcmd__meeting,start)
                cmd="voxtype__subcmd__meeting__subcmd__start"
                ;;
            voxtype__subcmd__meeting,status)
                cmd="voxtype__subcmd__meeting__subcmd__status"
                ;;
            voxtype__subcmd__meeting,stop)
                cmd="voxtype__subcmd__meeting__subcmd__stop"
                ;;
            voxtype__subcmd__meeting,suggest)
                cmd="voxtype__subcmd__meeting__subcmd__suggest"
                ;;
            voxtype__subcmd__meeting,summarize)
                cmd="voxtype__subcmd__meeting__subcmd__summarize"
                ;;
            voxtype__subcmd__meeting,title)
                cmd="voxtype__subcmd__meeting__subcmd__title"
                ;;
            voxtype__subcmd__meeting,todoist)
                cmd="voxtype__subcmd__meeting__subcmd__todoist"
                ;;
            voxtype__subcmd__meeting,view)
                cmd="voxtype__subcmd__meeting__subcmd__view"
                ;;
            voxtype__subcmd__meeting,watch)
                cmd="voxtype__subcmd__meeting__subcmd__watch"
                ;;
            voxtype__subcmd__meeting,waveform)
                cmd="voxtype__subcmd__meeting__subcmd__waveform"
                ;;
            voxtype__subcmd__meeting__subcmd__assistant,allow)
                cmd="voxtype__subcmd__meeting__subcmd__assistant__subcmd__allow"
                ;;
            voxtype__subcmd__meeting__subcmd__assistant,help)
                cmd="voxtype__subcmd__meeting__subcmd__assistant__subcmd__help"
                ;;
            voxtype__subcmd__meeting__subcmd__assistant,revoke)
                cmd="voxtype__subcmd__meeting__subcmd__assistant__subcmd__revoke"
                ;;
            voxtype__subcmd__meeting__subcmd__assistant,status)
                cmd="voxtype__subcmd__meeting__subcmd__assistant__subcmd__status"
                ;;
            voxtype__subcmd__meeting__subcmd__assistant__subcmd__help,allow)
                cmd="voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__allow"
                ;;
            voxtype__subcmd__meeting__subcmd__assistant__subcmd__help,help)
                cmd="voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__meeting__subcmd__assistant__subcmd__help,revoke)
                cmd="voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__revoke"
                ;;
            voxtype__subcmd__meeting__subcmd__assistant__subcmd__help,status)
                cmd="voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__status"
                ;;
            voxtype__subcmd__meeting__subcmd__calendar,clear)
                cmd="voxtype__subcmd__meeting__subcmd__calendar__subcmd__clear"
                ;;
            voxtype__subcmd__meeting__subcmd__calendar,help)
                cmd="voxtype__subcmd__meeting__subcmd__calendar__subcmd__help"
                ;;
            voxtype__subcmd__meeting__subcmd__calendar,set-ics)
                cmd="voxtype__subcmd__meeting__subcmd__calendar__subcmd__set__subcmd__ics"
                ;;
            voxtype__subcmd__meeting__subcmd__calendar,status)
                cmd="voxtype__subcmd__meeting__subcmd__calendar__subcmd__status"
                ;;
            voxtype__subcmd__meeting__subcmd__calendar__subcmd__help,clear)
                cmd="voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__clear"
                ;;
            voxtype__subcmd__meeting__subcmd__calendar__subcmd__help,help)
                cmd="voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__meeting__subcmd__calendar__subcmd__help,set-ics)
                cmd="voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__set__subcmd__ics"
                ;;
            voxtype__subcmd__meeting__subcmd__calendar__subcmd__help,status)
                cmd="voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__status"
                ;;
            voxtype__subcmd__meeting__subcmd__help,actions)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__actions"
                ;;
            voxtype__subcmd__meeting__subcmd__help,annotate)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__annotate"
                ;;
            voxtype__subcmd__meeting__subcmd__help,announcement)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__announcement"
                ;;
            voxtype__subcmd__meeting__subcmd__help,ask)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__ask"
                ;;
            voxtype__subcmd__meeting__subcmd__help,assistant)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__assistant"
                ;;
            voxtype__subcmd__meeting__subcmd__help,calendar)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__calendar"
                ;;
            voxtype__subcmd__meeting__subcmd__help,delete)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__delete"
                ;;
            voxtype__subcmd__meeting__subcmd__help,delete-line)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__delete__subcmd__line"
                ;;
            voxtype__subcmd__meeting__subcmd__help,edit)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__edit"
                ;;
            voxtype__subcmd__meeting__subcmd__help,export)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__export"
                ;;
            voxtype__subcmd__meeting__subcmd__help,help)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__meeting__subcmd__help,import)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__import"
                ;;
            voxtype__subcmd__meeting__subcmd__help,label)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__label"
                ;;
            voxtype__subcmd__meeting__subcmd__help,list)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__list"
                ;;
            voxtype__subcmd__meeting__subcmd__help,my-name)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__my__subcmd__name"
                ;;
            voxtype__subcmd__meeting__subcmd__help,notes)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__notes"
                ;;
            voxtype__subcmd__meeting__subcmd__help,notice)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__notice"
                ;;
            voxtype__subcmd__meeting__subcmd__help,pause)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__pause"
                ;;
            voxtype__subcmd__meeting__subcmd__help,play)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__play"
                ;;
            voxtype__subcmd__meeting__subcmd__help,reassign)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__reassign"
                ;;
            voxtype__subcmd__meeting__subcmd__help,recover)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__recover"
                ;;
            voxtype__subcmd__meeting__subcmd__help,resume)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__resume"
                ;;
            voxtype__subcmd__meeting__subcmd__help,retranscribe)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__retranscribe"
                ;;
            voxtype__subcmd__meeting__subcmd__help,search)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__search"
                ;;
            voxtype__subcmd__meeting__subcmd__help,share)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__share"
                ;;
            voxtype__subcmd__meeting__subcmd__help,show)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__show"
                ;;
            voxtype__subcmd__meeting__subcmd__help,soundcheck)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__soundcheck"
                ;;
            voxtype__subcmd__meeting__subcmd__help,speaker-host)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__speaker__subcmd__host"
                ;;
            voxtype__subcmd__meeting__subcmd__help,start)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__start"
                ;;
            voxtype__subcmd__meeting__subcmd__help,status)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__status"
                ;;
            voxtype__subcmd__meeting__subcmd__help,stop)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__stop"
                ;;
            voxtype__subcmd__meeting__subcmd__help,suggest)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__suggest"
                ;;
            voxtype__subcmd__meeting__subcmd__help,summarize)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__summarize"
                ;;
            voxtype__subcmd__meeting__subcmd__help,title)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__title"
                ;;
            voxtype__subcmd__meeting__subcmd__help,todoist)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__todoist"
                ;;
            voxtype__subcmd__meeting__subcmd__help,view)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__view"
                ;;
            voxtype__subcmd__meeting__subcmd__help,watch)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__watch"
                ;;
            voxtype__subcmd__meeting__subcmd__help,waveform)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__waveform"
                ;;
            voxtype__subcmd__meeting__subcmd__help__subcmd__assistant,allow)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__allow"
                ;;
            voxtype__subcmd__meeting__subcmd__help__subcmd__assistant,revoke)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__revoke"
                ;;
            voxtype__subcmd__meeting__subcmd__help__subcmd__assistant,status)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__status"
                ;;
            voxtype__subcmd__meeting__subcmd__help__subcmd__calendar,clear)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__clear"
                ;;
            voxtype__subcmd__meeting__subcmd__help__subcmd__calendar,set-ics)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__set__subcmd__ics"
                ;;
            voxtype__subcmd__meeting__subcmd__help__subcmd__calendar,status)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__status"
                ;;
            voxtype__subcmd__meeting__subcmd__help__subcmd__todoist,connect)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__connect"
                ;;
            voxtype__subcmd__meeting__subcmd__help__subcmd__todoist,disconnect)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__disconnect"
                ;;
            voxtype__subcmd__meeting__subcmd__help__subcmd__todoist,status)
                cmd="voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__status"
                ;;
            voxtype__subcmd__meeting__subcmd__todoist,connect)
                cmd="voxtype__subcmd__meeting__subcmd__todoist__subcmd__connect"
                ;;
            voxtype__subcmd__meeting__subcmd__todoist,disconnect)
                cmd="voxtype__subcmd__meeting__subcmd__todoist__subcmd__disconnect"
                ;;
            voxtype__subcmd__meeting__subcmd__todoist,help)
                cmd="voxtype__subcmd__meeting__subcmd__todoist__subcmd__help"
                ;;
            voxtype__subcmd__meeting__subcmd__todoist,status)
                cmd="voxtype__subcmd__meeting__subcmd__todoist__subcmd__status"
                ;;
            voxtype__subcmd__meeting__subcmd__todoist__subcmd__help,connect)
                cmd="voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__connect"
                ;;
            voxtype__subcmd__meeting__subcmd__todoist__subcmd__help,disconnect)
                cmd="voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__disconnect"
                ;;
            voxtype__subcmd__meeting__subcmd__todoist__subcmd__help,help)
                cmd="voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__meeting__subcmd__todoist__subcmd__help,status)
                cmd="voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__status"
                ;;
            voxtype__subcmd__osd,help)
                cmd="voxtype__subcmd__osd__subcmd__help"
                ;;
            voxtype__subcmd__osd,preview)
                cmd="voxtype__subcmd__osd__subcmd__preview"
                ;;
            voxtype__subcmd__osd__subcmd__help,help)
                cmd="voxtype__subcmd__osd__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__osd__subcmd__help,preview)
                cmd="voxtype__subcmd__osd__subcmd__help__subcmd__preview"
                ;;
            voxtype__subcmd__record,cancel)
                cmd="voxtype__subcmd__record__subcmd__cancel"
                ;;
            voxtype__subcmd__record,help)
                cmd="voxtype__subcmd__record__subcmd__help"
                ;;
            voxtype__subcmd__record,start)
                cmd="voxtype__subcmd__record__subcmd__start"
                ;;
            voxtype__subcmd__record,stop)
                cmd="voxtype__subcmd__record__subcmd__stop"
                ;;
            voxtype__subcmd__record,toggle)
                cmd="voxtype__subcmd__record__subcmd__toggle"
                ;;
            voxtype__subcmd__record__subcmd__help,cancel)
                cmd="voxtype__subcmd__record__subcmd__help__subcmd__cancel"
                ;;
            voxtype__subcmd__record__subcmd__help,help)
                cmd="voxtype__subcmd__record__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__record__subcmd__help,start)
                cmd="voxtype__subcmd__record__subcmd__help__subcmd__start"
                ;;
            voxtype__subcmd__record__subcmd__help,stop)
                cmd="voxtype__subcmd__record__subcmd__help__subcmd__stop"
                ;;
            voxtype__subcmd__record__subcmd__help,toggle)
                cmd="voxtype__subcmd__record__subcmd__help__subcmd__toggle"
                ;;
            voxtype__subcmd__setup,browser-extension)
                cmd="voxtype__subcmd__setup__subcmd__browser__subcmd__extension"
                ;;
            voxtype__subcmd__setup,calibrate)
                cmd="voxtype__subcmd__setup__subcmd__calibrate"
                ;;
            voxtype__subcmd__setup,check)
                cmd="voxtype__subcmd__setup__subcmd__check"
                ;;
            voxtype__subcmd__setup,compositor)
                cmd="voxtype__subcmd__setup__subcmd__compositor"
                ;;
            voxtype__subcmd__setup,dms)
                cmd="voxtype__subcmd__setup__subcmd__dms"
                ;;
            voxtype__subcmd__setup,first-run)
                cmd="voxtype__subcmd__setup__subcmd__first__subcmd__run"
                ;;
            voxtype__subcmd__setup,gpu)
                cmd="voxtype__subcmd__setup__subcmd__gpu"
                ;;
            voxtype__subcmd__setup,help)
                cmd="voxtype__subcmd__setup__subcmd__help"
                ;;
            voxtype__subcmd__setup,icons)
                cmd="voxtype__subcmd__setup__subcmd__icons"
                ;;
            voxtype__subcmd__setup,lard)
                cmd="voxtype__subcmd__setup__subcmd__lard"
                ;;
            voxtype__subcmd__setup,migrate)
                cmd="voxtype__subcmd__setup__subcmd__migrate"
                ;;
            voxtype__subcmd__setup,model)
                cmd="voxtype__subcmd__setup__subcmd__model"
                ;;
            voxtype__subcmd__setup,npu)
                cmd="voxtype__subcmd__setup__subcmd__npu"
                ;;
            voxtype__subcmd__setup,omarchy)
                cmd="voxtype__subcmd__setup__subcmd__omarchy"
                ;;
            voxtype__subcmd__setup,onnx)
                cmd="voxtype__subcmd__setup__subcmd__onnx"
                ;;
            voxtype__subcmd__setup,osd)
                cmd="voxtype__subcmd__setup__subcmd__osd"
                ;;
            voxtype__subcmd__setup,parakeet)
                cmd="voxtype__subcmd__setup__subcmd__parakeet"
                ;;
            voxtype__subcmd__setup,punctuation)
                cmd="voxtype__subcmd__setup__subcmd__punctuation"
                ;;
            voxtype__subcmd__setup,quickshell)
                cmd="voxtype__subcmd__setup__subcmd__quickshell"
                ;;
            voxtype__subcmd__setup,remote)
                cmd="voxtype__subcmd__setup__subcmd__remote"
                ;;
            voxtype__subcmd__setup,skill)
                cmd="voxtype__subcmd__setup__subcmd__skill"
                ;;
            voxtype__subcmd__setup,systemd)
                cmd="voxtype__subcmd__setup__subcmd__systemd"
                ;;
            voxtype__subcmd__setup,vad)
                cmd="voxtype__subcmd__setup__subcmd__vad"
                ;;
            voxtype__subcmd__setup,variant)
                cmd="voxtype__subcmd__setup__subcmd__variant"
                ;;
            voxtype__subcmd__setup,waybar)
                cmd="voxtype__subcmd__setup__subcmd__waybar"
                ;;
            voxtype__subcmd__setup__subcmd__compositor,help)
                cmd="voxtype__subcmd__setup__subcmd__compositor__subcmd__help"
                ;;
            voxtype__subcmd__setup__subcmd__compositor,hyprland)
                cmd="voxtype__subcmd__setup__subcmd__compositor__subcmd__hyprland"
                ;;
            voxtype__subcmd__setup__subcmd__compositor,river)
                cmd="voxtype__subcmd__setup__subcmd__compositor__subcmd__river"
                ;;
            voxtype__subcmd__setup__subcmd__compositor,sway)
                cmd="voxtype__subcmd__setup__subcmd__compositor__subcmd__sway"
                ;;
            voxtype__subcmd__setup__subcmd__compositor__subcmd__help,help)
                cmd="voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__setup__subcmd__compositor__subcmd__help,hyprland)
                cmd="voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__hyprland"
                ;;
            voxtype__subcmd__setup__subcmd__compositor__subcmd__help,river)
                cmd="voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__river"
                ;;
            voxtype__subcmd__setup__subcmd__compositor__subcmd__help,sway)
                cmd="voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__sway"
                ;;
            voxtype__subcmd__setup__subcmd__help,browser-extension)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__browser__subcmd__extension"
                ;;
            voxtype__subcmd__setup__subcmd__help,calibrate)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__calibrate"
                ;;
            voxtype__subcmd__setup__subcmd__help,check)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__check"
                ;;
            voxtype__subcmd__setup__subcmd__help,compositor)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__compositor"
                ;;
            voxtype__subcmd__setup__subcmd__help,dms)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__dms"
                ;;
            voxtype__subcmd__setup__subcmd__help,first-run)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__first__subcmd__run"
                ;;
            voxtype__subcmd__setup__subcmd__help,gpu)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__gpu"
                ;;
            voxtype__subcmd__setup__subcmd__help,help)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__help"
                ;;
            voxtype__subcmd__setup__subcmd__help,icons)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__icons"
                ;;
            voxtype__subcmd__setup__subcmd__help,lard)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__lard"
                ;;
            voxtype__subcmd__setup__subcmd__help,migrate)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__migrate"
                ;;
            voxtype__subcmd__setup__subcmd__help,model)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__model"
                ;;
            voxtype__subcmd__setup__subcmd__help,npu)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__npu"
                ;;
            voxtype__subcmd__setup__subcmd__help,omarchy)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__omarchy"
                ;;
            voxtype__subcmd__setup__subcmd__help,onnx)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__onnx"
                ;;
            voxtype__subcmd__setup__subcmd__help,osd)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__osd"
                ;;
            voxtype__subcmd__setup__subcmd__help,parakeet)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__parakeet"
                ;;
            voxtype__subcmd__setup__subcmd__help,punctuation)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__punctuation"
                ;;
            voxtype__subcmd__setup__subcmd__help,quickshell)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__quickshell"
                ;;
            voxtype__subcmd__setup__subcmd__help,remote)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__remote"
                ;;
            voxtype__subcmd__setup__subcmd__help,skill)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__skill"
                ;;
            voxtype__subcmd__setup__subcmd__help,systemd)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__systemd"
                ;;
            voxtype__subcmd__setup__subcmd__help,vad)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__vad"
                ;;
            voxtype__subcmd__setup__subcmd__help,variant)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__variant"
                ;;
            voxtype__subcmd__setup__subcmd__help,waybar)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__waybar"
                ;;
            voxtype__subcmd__setup__subcmd__help__subcmd__compositor,hyprland)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__hyprland"
                ;;
            voxtype__subcmd__setup__subcmd__help__subcmd__compositor,river)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__river"
                ;;
            voxtype__subcmd__setup__subcmd__help__subcmd__compositor,sway)
                cmd="voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__sway"
                ;;
            *)
                ;;
        esac
    done

    case "${cmd}" in
        voxtype)
            opts="-c -v -q -h -V --config --oneshot --verbose --tray --omarchy-link-settings-plugin --quiet --model --engine --source --local-engine --cloud-engine --local-fallback --no-local-fallback --fallback-on-empty --no-fallback-on-empty --streaming-recovery --streaming-stop-timeout-secs --streaming-commit --streaming-preview-file --streaming-final-pass --gguf-model --gguf-architecture --gguf-language --gguf-backend --gguf-streaming --language --translate --threads --gpu-isolation --gpu-device --gpu-required --on-demand-loading --secondary-model --eager-processing --no-whisper-context-optimization --initial-prompt --flash-attention --whisper-mode --remote-endpoint --remote-provider --remote-path --remote-model --remote-api-key --remote-api-key-file --remote-timeout-secs --remote-send-auto-language --remote-fallback --remote-audio-format --remote-opus-bitrate-kbps --soniox-api-key --soniox-region --deepgram-api-key-file --xai-api-key-file --xai-endpoint --xai-format --xai-timeout-secs --assemblyai-api-key-file --assemblyai-cleanup --assemblyai-endpoint --assemblyai-timeout-secs --assemblyai-stt-prompt --assemblyai-llm-instruction --assemblyai-rewrite-mode --elevenlabs-api-key-file --elevenlabs-region --elevenlabs-language --elevenlabs-secondary-languages --elevenlabs-mode --elevenlabs-model --elevenlabs-realtime-model --elevenlabs-commit-strategy --elevenlabs-no-verbatim --elevenlabs-verbatim --elevenlabs-vad-silence-threshold-secs --voxtype-cloud-allow-custom-endpoint --voxtype-cloud-timeout-secs --hotkey --toggle --no-hotkey --cancel-key --paste-last-key --model-modifier --audio-device --max-duration --audio-feedback --no-audio-feedback --keep-failed-recordings --no-keep-failed-recordings --pause-media --duck-media --duck-media-volume --duck-media-fade-ms --dead-input-check --no-dead-input-check --dead-input-window --dead-input-threshold --wait-for-device --no-wait-for-device --clipboard --paste --restore-clipboard --restore-clipboard-delay-ms --driver --auto-submit --no-auto-submit --fallback-to-clipboard --no-fallback-to-clipboard --keep-undelivered-text --no-keep-undelivered-text --paste-keys --paste-keys-terminal --file-path --file-mode --pre-type-delay --wtype-delay --wtype-shift-prefix --type-delay --dotool-xkb-layout --dotool-xkb-variant --uinput-xkb-layout --uinput-xkb-variant --uinput-ready-command --eitype-xkb-layout --eitype-xkb-variant --pre-output-command --post-output-command --pre-recording-command --wait-for-modifier-release --no-wait-for-modifier-release --modifier-release-timeout-ms --lard-disfluency --no-lard-disfluency --lard-model-path --text-language --punctuation-casing --no-punctuation-casing --spoken-punctuation --no-spoken-punctuation --collapse-restarts --no-collapse-restarts --repair-sentence-breaks --no-repair-sentence-breaks --format-numbers --no-format-numbers --shift-enter-newlines --no-shift-enter-newlines --smart-auto-submit --no-smart-auto-submit --filter-fillers --no-filter-fillers --strip-model-punctuation --no-strip-model-punctuation --append-text --vad --vad-threshold --vad-backend --vad-min-speech-ms --post-process-backend --post-process-model --post-process-url --post-process-api-key-file --post-process-prompt --post-process-reasoning-effort --summary-backend --summary-omarchy-model --summary-openai-url --summary-openai-model --summary-openai-api-key-file --history --history-paused --history-retention-days --history-exclude-apps --history-record-app --history-record-window-title --api --api-host --api-port --api-max-upload-mb --api-max-audio-secs --api-max-queued-requests --api-key-file --help --version daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 1 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --config)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -c)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --tray)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --omarchy-link-settings-plugin)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --engine)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --source)
                    COMPREPLY=($(compgen -W "local cloud" -- "${cur}"))
                    return 0
                    ;;
                --local-engine)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --cloud-engine)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --streaming-recovery)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --streaming-stop-timeout-secs)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --streaming-commit)
                    COMPREPLY=($(compgen -W "live on_stop" -- "${cur}"))
                    return 0
                    ;;
                --streaming-preview-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --streaming-final-pass)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --gguf-model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --gguf-architecture)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --gguf-language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --gguf-backend)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --threads)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --gpu-device)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --secondary-model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --initial-prompt)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --whisper-mode)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --remote-endpoint)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --remote-provider)
                    COMPREPLY=($(compgen -W "groq openai together mistral aiapi_network" -- "${cur}"))
                    return 0
                    ;;
                --remote-path)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --remote-model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --remote-api-key)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --remote-api-key-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --remote-timeout-secs)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --remote-send-auto-language)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --remote-audio-format)
                    COMPREPLY=($(compgen -W "wav opus" -- "${cur}"))
                    return 0
                    ;;
                --remote-opus-bitrate-kbps)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --soniox-api-key)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --soniox-region)
                    COMPREPLY=($(compgen -W "us eu jp in" -- "${cur}"))
                    return 0
                    ;;
                --deepgram-api-key-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --xai-api-key-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --xai-endpoint)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --xai-format)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --xai-timeout-secs)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --assemblyai-api-key-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --assemblyai-cleanup)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --assemblyai-endpoint)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --assemblyai-timeout-secs)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --assemblyai-stt-prompt)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --assemblyai-llm-instruction)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --assemblyai-rewrite-mode)
                    COMPREPLY=($(compgen -W "smart fast" -- "${cur}"))
                    return 0
                    ;;
                --elevenlabs-api-key-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --elevenlabs-region)
                    COMPREPLY=($(compgen -W "global us eu india singapore" -- "${cur}"))
                    return 0
                    ;;
                --elevenlabs-language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --elevenlabs-secondary-languages)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --elevenlabs-mode)
                    COMPREPLY=($(compgen -W "batch realtime partials" -- "${cur}"))
                    return 0
                    ;;
                --elevenlabs-model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --elevenlabs-realtime-model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --elevenlabs-commit-strategy)
                    COMPREPLY=($(compgen -W "vad manual" -- "${cur}"))
                    return 0
                    ;;
                --elevenlabs-vad-silence-threshold-secs)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --voxtype-cloud-timeout-secs)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --hotkey)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --cancel-key)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --paste-last-key)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --model-modifier)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --audio-device)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --max-duration)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --duck-media-volume)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --duck-media-fade-ms)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --dead-input-window)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --dead-input-threshold)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --restore-clipboard-delay-ms)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --driver)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --paste-keys)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --paste-keys-terminal)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --file-path)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --file-mode)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --pre-type-delay)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --wtype-delay)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --type-delay)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --dotool-xkb-layout)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --dotool-xkb-variant)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --uinput-xkb-layout)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --uinput-xkb-variant)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --uinput-ready-command)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --eitype-xkb-layout)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --eitype-xkb-variant)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --pre-output-command)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --post-output-command)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --pre-recording-command)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --modifier-release-timeout-ms)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --lard-model-path)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --text-language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --append-text)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --vad-threshold)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --vad-backend)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --vad-min-speech-ms)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --post-process-backend)
                    COMPREPLY=($(compgen -W "command omarchy openai" -- "${cur}"))
                    return 0
                    ;;
                --post-process-model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --post-process-url)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --post-process-api-key-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --post-process-prompt)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --post-process-reasoning-effort)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --summary-backend)
                    COMPREPLY=($(compgen -W "disabled agent local remote omarchy openai" -- "${cur}"))
                    return 0
                    ;;
                --summary-omarchy-model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --summary-openai-url)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --summary-openai-model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --summary-openai-api-key-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --history)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --history-paused)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --history-retention-days)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --history-exclude-apps)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --history-record-app)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --history-record-window-title)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --api)
                    COMPREPLY=($(compgen -W "true false" -- "${cur}"))
                    return 0
                    ;;
                --api-host)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --api-port)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --api-max-upload-mb)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --api-max-audio-secs)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --api-max-queued-requests)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --api-key-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise)
            opts="-h --json --show-dismissed --oneshot --help review apply dismiss undo benchmark help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__apply)
            opts="-y -h --yes --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__benchmark)
            opts="-h --consent --clear --timeout-secs --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --timeout-secs)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__dismiss)
            opts="-h --snooze-days --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --snooze-days)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__help)
            opts="review apply dismiss undo benchmark help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__help__subcmd__apply)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__help__subcmd__benchmark)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__help__subcmd__dismiss)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__help__subcmd__review)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__help__subcmd__undo)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__review)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__advise__subcmd__undo)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__check__subcmd__update)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__cloud)
            opts="-h --oneshot --help trial status device-id plans help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__cloud__subcmd__device__subcmd__id)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__cloud__subcmd__help)
            opts="trial status device-id plans help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__cloud__subcmd__help__subcmd__device__subcmd__id)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__cloud__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__cloud__subcmd__help__subcmd__plans)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__cloud__subcmd__help__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__cloud__subcmd__help__subcmd__trial)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__cloud__subcmd__plans)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__cloud__subcmd__status)
            opts="-h --online --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__cloud__subcmd__trial)
            opts="-y -h --yes --bridge --no-activate --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config)
            opts="-h --oneshot --help select-model validate-selection set unset rename-profile get schema help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__get)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__help)
            opts="select-model validate-selection set unset rename-profile get schema help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__help__subcmd__get)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__help__subcmd__rename__subcmd__profile)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__help__subcmd__schema)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__help__subcmd__select__subcmd__model)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__help__subcmd__set)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__help__subcmd__unset)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__help__subcmd__validate__subcmd__selection)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__rename__subcmd__profile)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__schema)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__select__subcmd__model)
            opts="-h --language --keep-source --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__set)
            opts="-h --stdin --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__unset)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__config__subcmd__validate__subcmd__selection)
            opts="-h --require-idle --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__configure)
            opts="-h --force-package-mode --probe-audio-devices --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__daemon)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate)
            opts="-h --oneshot --help start stop toggle cancel status help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__cancel)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__help)
            opts="start stop toggle cancel status help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__help__subcmd__cancel)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__help__subcmd__start)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__help__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__help__subcmd__stop)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__help__subcmd__toggle)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__start)
            opts="-h --stdout --exec --output-mode --file --model --language --profile --foreground --no-vad --no-feedback --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --exec)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --output-mode)
                    COMPREPLY=($(compgen -W "type clipboard paste file" -- "${cur}"))
                    return 0
                    ;;
                --file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --profile)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__status)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__stop)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__dictate__subcmd__toggle)
            opts="-h --stdout --exec --output-mode --file --model --language --profile --foreground --no-vad --no-feedback --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --exec)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --output-mode)
                    COMPREPLY=($(compgen -W "type clipboard paste file" -- "${cur}"))
                    return 0
                    ;;
                --file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --profile)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__doctor)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help)
            opts="daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__advise)
            opts="review apply dismiss undo benchmark"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__advise__subcmd__apply)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__advise__subcmd__benchmark)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__advise__subcmd__dismiss)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__advise__subcmd__review)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__advise__subcmd__undo)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__check__subcmd__update)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__cloud)
            opts="trial status device-id plans"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__cloud__subcmd__device__subcmd__id)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__cloud__subcmd__plans)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__cloud__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__cloud__subcmd__trial)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__config)
            opts="select-model validate-selection set unset rename-profile get schema"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__config__subcmd__get)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__config__subcmd__rename__subcmd__profile)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__config__subcmd__schema)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__config__subcmd__select__subcmd__model)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__config__subcmd__set)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__config__subcmd__unset)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__config__subcmd__validate__subcmd__selection)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__configure)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__daemon)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__dictate)
            opts="start stop toggle cancel status"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__dictate__subcmd__cancel)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__dictate__subcmd__start)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__dictate__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__dictate__subcmd__stop)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__dictate__subcmd__toggle)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__doctor)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history)
            opts="view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__clear)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__copy)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__correct)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__delete)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__disable)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__enable)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__list)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__paste)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__pause)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__reindex)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__resume)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__retention)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__rule)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__search)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__show)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__history__subcmd__view)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__info)
            opts="variants devices models accel engines presets recommend styles"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__info__subcmd__accel)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__info__subcmd__devices)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__info__subcmd__engines)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__info__subcmd__models)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__info__subcmd__presets)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__info__subcmd__recommend)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__info__subcmd__styles)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__info__subcmd__variants)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__keys)
            opts="set remove check status"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__keys__subcmd__check)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__keys__subcmd__remove)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__keys__subcmd__set)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__keys__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__learn)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting)
            opts="start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__actions)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__annotate)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__announcement)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__ask)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__assistant)
            opts="allow revoke status"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__allow)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__revoke)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__calendar)
            opts="set-ics clear status"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__clear)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__set__subcmd__ics)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__delete)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__delete__subcmd__line)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__edit)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__export)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__import)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__label)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__list)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__my__subcmd__name)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__notes)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__notice)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__pause)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__play)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__reassign)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__recover)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__resume)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__retranscribe)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__search)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__share)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__show)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__soundcheck)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__speaker__subcmd__host)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__start)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__stop)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__suggest)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__summarize)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__title)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__todoist)
            opts="connect disconnect status"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__connect)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__disconnect)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__view)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__watch)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__meeting__subcmd__waveform)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__osd)
            opts="preview"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__osd__subcmd__preview)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__paste__subcmd__last)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__record)
            opts="start stop toggle cancel"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__record__subcmd__cancel)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__record__subcmd__start)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__record__subcmd__stop)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__record__subcmd__toggle)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__settings)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup)
            opts="check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__browser__subcmd__extension)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__calibrate)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__check)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__compositor)
            opts="hyprland sway river"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__hyprland)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__river)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__sway)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__dms)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__first__subcmd__run)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__gpu)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__icons)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__lard)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__migrate)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__model)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__npu)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__omarchy)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__onnx)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__osd)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__parakeet)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__punctuation)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__quickshell)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__remote)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__skill)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__systemd)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__vad)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__variant)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__setup__subcmd__waybar)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__stats)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__transcribe)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__help__subcmd__transcribe__subcmd__worker)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history)
            opts="-n -h --json --limit --failed --oneshot --help view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --limit)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -n)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__clear)
            opts="-y -h --before --yes --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --before)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__copy)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__correct)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__delete)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__disable)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__enable)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help)
            opts="view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__clear)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__copy)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__correct)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__delete)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__disable)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__enable)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__list)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__paste)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__pause)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__reindex)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__resume)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__retention)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__rule)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__search)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__show)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__help__subcmd__view)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__list)
            opts="-n -h --limit --failed --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --limit)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -n)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__paste)
            opts="-h --delay-ms --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --delay-ms)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__pause)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__reindex)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__resume)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__retention)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__rule)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__search)
            opts="-n -h --limit --since --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --limit)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -n)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --since)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__show)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__status)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__history__subcmd__view)
            opts="-h --tui --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info)
            opts="-h --oneshot --help variants devices models accel engines presets recommend styles help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__accel)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__devices)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__engines)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__help)
            opts="variants devices models accel engines presets recommend styles help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__help__subcmd__accel)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__help__subcmd__devices)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__help__subcmd__engines)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__help__subcmd__models)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__help__subcmd__presets)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__help__subcmd__recommend)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__help__subcmd__styles)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__help__subcmd__variants)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__models)
            opts="-h --json --engine --verify --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --engine)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__presets)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__recommend)
            opts="-h --language --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__styles)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__info__subcmd__variants)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__keys)
            opts="-h --oneshot --help set remove check status help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__keys__subcmd__check)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__keys__subcmd__help)
            opts="set remove check status help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__keys__subcmd__help__subcmd__check)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__keys__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__keys__subcmd__help__subcmd__remove)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__keys__subcmd__help__subcmd__set)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__keys__subcmd__help__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__keys__subcmd__remove)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__keys__subcmd__set)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__keys__subcmd__status)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__learn)
            opts="-h --from-selection --from-clipboard --from-stdin --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting)
            opts="-h --oneshot --help start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__actions)
            opts="-h --send --all --pick --mine --resend --in --project --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --send)
                    COMPREPLY=($(compgen -W "todoist reminder" -- "${cur}"))
                    return 0
                    ;;
                --pick)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --in)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --project)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__annotate)
            opts="-h --highlight --remove --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__announcement)
            opts="-h --voice --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --voice)
                    COMPREPLY=($(compgen -W "kokoro jessica" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__ask)
            opts="-h --last --json --notify --agent --local --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --last)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --agent)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__assistant)
            opts="-h --oneshot --help allow revoke status help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__assistant__subcmd__allow)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__assistant__subcmd__help)
            opts="allow revoke status help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__allow)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__revoke)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__assistant__subcmd__revoke)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__assistant__subcmd__status)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__calendar)
            opts="-h --oneshot --help set-ics clear status help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__calendar__subcmd__clear)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__calendar__subcmd__help)
            opts="set-ics clear status help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__clear)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__set__subcmd__ics)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__calendar__subcmd__set__subcmd__ics)
            opts="-h --no-check --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__calendar__subcmd__status)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__delete)
            opts="-f -h --force --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__delete__subcmd__line)
            opts="-h --restore --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__edit)
            opts="-h --reset --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__export)
            opts="-f -o -h --format --output --timestamps --speakers --metadata --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --format)
                    COMPREPLY=($(compgen -W "markdown text json srt vtt" -- "${cur}"))
                    return 0
                    ;;
                -f)
                    COMPREPLY=($(compgen -W "markdown text json srt vtt" -- "${cur}"))
                    return 0
                    ;;
                --output)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -o)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help)
            opts="start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__actions)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__annotate)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__announcement)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__ask)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__assistant)
            opts="allow revoke status"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__allow)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__revoke)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__calendar)
            opts="set-ics clear status"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__clear)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__set__subcmd__ics)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__delete)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__delete__subcmd__line)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__edit)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__export)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__import)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__label)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__list)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__my__subcmd__name)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__notes)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__notice)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__pause)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__play)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__reassign)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__recover)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__resume)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__retranscribe)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__search)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__share)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__show)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__soundcheck)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__speaker__subcmd__host)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__start)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__stop)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__suggest)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__summarize)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__title)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__todoist)
            opts="connect disconnect status"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__connect)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__disconnect)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__view)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__watch)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__help__subcmd__waveform)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__import)
            opts="-t -h --title --engine --model --language --date --channels --diarization --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --title)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -t)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --engine)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --date)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --channels)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --diarization)
                    COMPREPLY=($(compgen -W "simple ml hybrid" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__label)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__list)
            opts="-l -h --limit --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --limit)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -l)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__my__subcmd__name)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__notes)
            opts="-h --append --set-file --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --append)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --set-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__notice)
            opts="-h --ack --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__pause)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__play)
            opts="-h --segment --at --track --stop --status --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --segment)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --at)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --track)
                    COMPREPLY=($(compgen -W "mixed mic loopback" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__reassign)
            opts="-h --reset --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__recover)
            opts="-h --finish --discard --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --finish)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --discard)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__resume)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__retranscribe)
            opts="-h --engine --model --language --diarization --keep-edits --discard-edits --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --engine)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --diarization)
                    COMPREPLY=($(compgen -W "simple ml hybrid" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__search)
            opts="-l -h --limit --speaker --since --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --limit)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -l)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --speaker)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --since)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__share)
            opts="-f -o -h --transcript --format --to --output --command --preview --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --format)
                    COMPREPLY=($(compgen -W "md markdown txt text html" -- "${cur}"))
                    return 0
                    ;;
                -f)
                    COMPREPLY=($(compgen -W "md markdown txt text html" -- "${cur}"))
                    return 0
                    ;;
                --to)
                    COMPREPLY=($(compgen -W "clipboard file email command" -- "${cur}"))
                    return 0
                    ;;
                --output)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -o)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --command)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__show)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__soundcheck)
            opts="-h --seconds --json --stop --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --seconds)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__speaker__subcmd__host)
            opts="-h --events --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --events)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__start)
            opts="-t -h --title --engine --model --language --url --window-title --diarization --announce --no-announce --announcement-file --announcement-voice --announcement-volume --speaker-names --speaker-events --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --title)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -t)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --engine)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --url)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --window-title)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --diarization)
                    COMPREPLY=($(compgen -W "simple ml hybrid" -- "${cur}"))
                    return 0
                    ;;
                --announcement-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --announcement-voice)
                    COMPREPLY=($(compgen -W "kokoro jessica" -- "${cur}"))
                    return 0
                    ;;
                --announcement-volume)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --speaker-names)
                    COMPREPLY=($(compgen -W "auto off" -- "${cur}"))
                    return 0
                    ;;
                --speaker-events)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__status)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__stop)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__suggest)
            opts="-h --dry-run --watch --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__summarize)
            opts="-f -o -h --format --output --regenerate --agent --local --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --format)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -f)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --output)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                -o)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --agent)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__title)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__todoist)
            opts="-h --oneshot --help connect disconnect status help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__todoist__subcmd__connect)
            opts="-h --timeout --no-browser --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --timeout)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__todoist__subcmd__disconnect)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__todoist__subcmd__help)
            opts="connect disconnect status help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__connect)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__disconnect)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__status)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__todoist__subcmd__status)
            opts="-h --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__view)
            opts="-h --ask-id --tab --ask --no-open --minimize --expand --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --ask-id)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --tab)
                    COMPREPLY=($(compgen -W "transcript notes ask summary" -- "${cur}"))
                    return 0
                    ;;
                --ask)
                    COMPREPLY=($(compgen -W "last-5m last-speaker actions" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__watch)
            opts="-h --json --levels --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__meeting__subcmd__waveform)
            opts="-h --buckets --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --buckets)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__osd)
            opts="-h --oneshot --help preview help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__osd__subcmd__help)
            opts="preview help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__osd__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__osd__subcmd__help__subcmd__preview)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__osd__subcmd__preview)
            opts="-h --frontend --layout --position --palette --width-px --height-px --margin-px --opacity --gain --duration --stop --probe --json --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --frontend)
                    COMPREPLY=($(compgen -W "auto gtk4 native quickshell" -- "${cur}"))
                    return 0
                    ;;
                --layout)
                    COMPREPLY=($(compgen -W "compact wide minimal tile orb pill shell custom" -- "${cur}"))
                    return 0
                    ;;
                --position)
                    COMPREPLY=($(compgen -W "bottom-center top-center bottom-left bottom-right top-left top-right" -- "${cur}"))
                    return 0
                    ;;
                --palette)
                    COMPREPLY=($(compgen -W "omarchy fallback package custom" -- "${cur}"))
                    return 0
                    ;;
                --width-px)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --height-px)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --margin-px)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --opacity)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --gain)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --duration)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__paste__subcmd__last)
            opts="-h --delay-ms --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --delay-ms)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__record)
            opts="-h --oneshot --help start stop toggle cancel help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__record__subcmd__cancel)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__record__subcmd__help)
            opts="start stop toggle cancel help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__record__subcmd__help__subcmd__cancel)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__record__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__record__subcmd__help__subcmd__start)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__record__subcmd__help__subcmd__stop)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__record__subcmd__help__subcmd__toggle)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__record__subcmd__start)
            opts="-h --type --clipboard --paste --file --model --language --profile --auto-submit --no-auto-submit --shift-enter-newlines --no-shift-enter-newlines --no-osd --no-feedback --smart-auto-submit --no-smart-auto-submit --stdout --exec --foreground --no-vad --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --profile)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --exec)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__record__subcmd__stop)
            opts="-h --type --clipboard --paste --wait --json --timeout --wait-file --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --timeout)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --wait-file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__record__subcmd__toggle)
            opts="-h --type --clipboard --paste --file --model --language --profile --auto-submit --no-auto-submit --shift-enter-newlines --no-shift-enter-newlines --no-osd --no-feedback --smart-auto-submit --no-smart-auto-submit --stdout --exec --foreground --no-vad --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --file)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --profile)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --exec)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__settings)
            opts="-h --section --setup --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --section)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --setup)
                    COMPREPLY=($(compgen -W "local cloud" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup)
            opts="-h --download --model --quiet --no-post-install --activate --progress-format --oneshot --help check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --progress-format)
                    COMPREPLY=($(compgen -W "human json" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__browser__subcmd__extension)
            opts="-h --install --status --json --uninstall --browser --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --browser)
                    COMPREPLY=($(compgen -W "chrome chromium brave edge vivaldi all" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__calibrate)
            opts="-y -h --json --phrases --candidates --dry-run --yes --keep-recordings --allow-download --max-candidates --timeout-secs --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --phrases)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --candidates)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --max-candidates)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --timeout-secs)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__check)
            opts="-h --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__compositor)
            opts="-h --oneshot --help hyprland sway river help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__compositor__subcmd__help)
            opts="hyprland sway river help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__hyprland)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__river)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__sway)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__compositor__subcmd__hyprland)
            opts="-h --uninstall --status --show --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__compositor__subcmd__river)
            opts="-h --uninstall --status --show --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__compositor__subcmd__sway)
            opts="-h --uninstall --status --show --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__dms)
            opts="-h --install --uninstall --qml --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__first__subcmd__run)
            opts="-h --language --json --download --progress-format --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --progress-format)
                    COMPREPLY=($(compgen -W "human json" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__gpu)
            opts="-h --enable --disable --status --retry --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help)
            opts="check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__browser__subcmd__extension)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__calibrate)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__check)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__compositor)
            opts="hyprland sway river"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__hyprland)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__river)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__sway)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 5 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__dms)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__first__subcmd__run)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__gpu)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__help)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__icons)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__lard)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__migrate)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__model)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__npu)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__omarchy)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__onnx)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__osd)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__parakeet)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__punctuation)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__quickshell)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__remote)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__skill)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__systemd)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__vad)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__variant)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__help__subcmd__waybar)
            opts=""
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 4 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__icons)
            opts="-h --uninstall --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__lard)
            opts="-h --source --url --status --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --source)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --url)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__migrate)
            opts="-y -h --json --accept --profile --decline --cleanup --cleanup-binaries --elevate --yes --progress-format --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --accept)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --profile)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --decline)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --progress-format)
                    COMPREPLY=($(compgen -W "human json" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__model)
            opts="-h --list --set --restart --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --set)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__npu)
            opts="-h --enable --disable --status --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__omarchy)
            opts="-y -h --status --json --replace --remove --restart-shell --yes --dismiss-copy --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__onnx)
            opts="-h --enable --disable --status --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__osd)
            opts="-h --recipe --list --dry-run --status --json --use-auto --dismiss-offer --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --recipe)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__parakeet)
            opts="-h --enable --disable --status --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__punctuation)
            opts="-h --status --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__quickshell)
            opts="-h --target --source --force --print-bindings --bridge --bridge-target --skip-bridge --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --target)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --source)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --bridge)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --bridge-target)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__remote)
            opts="-h --provider --list --status --disable --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --provider)
                    COMPREPLY=($(compgen -W "groq openai together mistral aiapi_network" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__skill)
            opts="-h --status --json --remove --force --target --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --target)
                    COMPREPLY=($(compgen -W "claude agents all" -- "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__systemd)
            opts="-h --uninstall --status --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__vad)
            opts="-h --status --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__variant)
            opts="-h --to --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --to)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__setup__subcmd__waybar)
            opts="-h --json --css --install --uninstall --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 3 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__stats)
            opts="-h --lines --format --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --lines)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --format)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__status)
            opts="-h --follow --format --extended --icon-theme --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --format)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --icon-theme)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__transcribe)
            opts="-h --engine --raw --plain --output --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --engine)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
        voxtype__subcmd__transcribe__subcmd__worker)
            opts="-h --model --language --translate --threads --initial-prompt --oneshot --help"
            if [[ ${cur} == -* || ${COMP_CWORD} -eq 2 ]] ; then
                COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
                return 0
            fi
            case "${prev}" in
                --model)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --language)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --threads)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                --initial-prompt)
                    COMPREPLY=($(compgen -f "${cur}"))
                    return 0
                    ;;
                *)
                    COMPREPLY=()
                    ;;
            esac
            COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            return 0
            ;;
    esac
}

if [[ "${BASH_VERSINFO[0]}" -eq 4 && "${BASH_VERSINFO[1]}" -ge 4 || "${BASH_VERSINFO[0]}" -gt 4 ]]; then
    complete -F _voxtype -o nosort -o bashdefault -o default voxtype
else
    complete -F _voxtype -o bashdefault -o default voxtype
fi
